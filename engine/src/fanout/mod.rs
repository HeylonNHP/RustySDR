//! Fan-out of the sample stream to independent consumers.
//!
//! Each consumer of the sample stream gets its own single-producer,
//! single-consumer ring. The capture thread copies every block it receives
//! into every ring and never waits for a consumer to catch up: a consumer
//! that has fallen behind loses whole blocks, which are counted for that ring
//! and logged.
//!
//! Consumers are added and removed by message. The capture thread applies
//! those messages between blocks, so a consumer never receives half a block,
//! and a removed consumer stops receiving at a block boundary.
//!
//! # Releasing a removed ring
//!
//! A ring holds a mebibyte of samples, and releasing that memory on the
//! capture thread would stall it. The two ends of a ring share one
//! allocation, so the memory is released when the last end is dropped — and
//! which thread drops it is not something the capture thread gets to choose.
//!
//! So the capture thread does not drop the end it holds when a consumer is
//! removed. It hands that end back to the control side, which drops it
//! there. The memory is then released on whichever of the control side or
//! the consumer's own thread lets go of its end last. Removing a consumer
//! therefore never releases a ring on the capture thread.
//!
//! The one exception is teardown: when the whole fan-out is dropped, the
//! capture thread releases whatever rings it still holds as it goes.
//!
//! # The control channel
//!
//! The channel that carries the add and remove messages is engine-internal:
//! the engine's scheduler decides which consumers exist, and the user
//! interface does not drive consumer lifetime yet. There is therefore no
//! `messages::Command` for it; when the interface does gain that control, the
//! scheduler can translate it into the messages used here.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use num_complex::Complex32;
use ringbuf::traits::{Consumer as _, Observer as _, Producer as _, Split};
use ringbuf::{CreateError, HeapCons, HeapProd, HeapRb};

use crate::device::BLOCK_SAMPLES;

/// Samples in one consumer's ring: four blocks, a mebibyte of [`Complex32`].
///
/// The ring holds whole blocks, so that a consumer which falls behind loses
/// blocks rather than fragments of one. Four blocks is about 64 ms of signal
/// at 2.048 MS/s: long enough to ride out a scheduling delay on the
/// consumer's thread, short enough that a stalled consumer is noticed
/// quickly.
pub const RING_CAPACITY_SAMPLES: usize = 4 * BLOCK_SAMPLES;

/// Blocks dropped in a row before a lagging consumer is reported again.
const LAG_REPORT_BLOCKS: u32 = 64;

/// Identifies one consumer of the sample stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConsumerId(pub u64);

/// A consumer of the sample stream: the read end of its ring.
///
/// The consumer owns the end of the ring and reads samples from it. It also
/// carries the count of samples this consumer has lost, which the capture
/// thread updates as it drops blocks.
pub struct Consumer {
    id: ConsumerId,
    reader: HeapCons<Complex32>,
    lost: Arc<AtomicU64>,
}

impl Consumer {
    /// Which consumer this is.
    pub fn id(&self) -> ConsumerId {
        self.id
    }

    /// Copy up to `out.len()` samples out of the ring.
    ///
    /// Returns how many samples were copied. The capture thread only ever
    /// copies whole blocks into a ring, so reading [`BLOCK_SAMPLES`] at a time
    /// keeps a consumer aligned with the blocks it was sent.
    pub fn read(&mut self, out: &mut [Complex32]) -> usize {
        self.reader.pop_slice(out)
    }

    /// Samples dropped for this consumer since it was added.
    pub fn samples_lost(&self) -> u64 {
        self.lost.load(Ordering::Relaxed)
    }

    /// Samples still waiting in the ring.
    pub fn queued(&self) -> usize {
        self.reader.occupied_len()
    }
}

impl fmt::Debug for Consumer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Consumer")
            .field("id", &self.id)
            .field("samples_lost", &self.samples_lost())
            .finish_non_exhaustive()
    }
}

/// The capture side of the fan-out: one ring per consumer.
///
/// The capture thread owns this and calls [`Fanout::copy_block`] with each
/// block it receives.
pub struct Fanout {
    slots: Vec<Slot>,
    commands: flume::Receiver<Command>,
    retired: flume::Sender<Retired>,
    total_lost: Arc<AtomicU64>,
}

/// One consumer's ring, on the capture side.
struct Slot {
    id: ConsumerId,
    producer: HeapProd<Complex32>,
    lost: Arc<AtomicU64>,
    /// Whether this consumer has already been reported as falling behind.
    lagging: bool,
    /// Blocks dropped in a row, used to report a persistent stall.
    dropped_blocks: u32,
}

/// A message from the control side to the capture side.
enum Command {
    /// Start copying blocks into a new consumer's ring.
    Add {
        id: ConsumerId,
        producer: HeapProd<Complex32>,
        lost: Arc<AtomicU64>,
    },
    /// Stop copying blocks into a consumer's ring.
    Remove { id: ConsumerId },
}

/// A consumer's ring, handed back by the capture side when it is removed.
///
/// The capture side sends the producer end of the ring here rather than
/// dropping it, so that the ring's memory is not released on the capture
/// thread.
struct Retired {
    id: ConsumerId,
    producer: HeapProd<Complex32>,
}

impl Fanout {
    /// Create the capture side of the fan-out and the control side that
    /// drives it.
    ///
    /// The capture side belongs to the capture thread; the control side
    /// belongs to whichever thread decides which consumers should exist.
    pub fn create() -> (Fanout, FanoutControl) {
        let (command_tx, command_rx) = flume::unbounded();
        let (retired_tx, retired_rx) = flume::unbounded();
        let total_lost = Arc::new(AtomicU64::new(0));
        (
            Fanout {
                slots: Vec::new(),
                commands: command_rx,
                retired: retired_tx,
                total_lost: Arc::clone(&total_lost),
            },
            FanoutControl {
                commands: command_tx,
                retired: retired_rx,
                next_id: AtomicU64::new(0),
                total_lost,
            },
        )
    }

    /// Copy one block into every consumer's ring.
    ///
    /// Never blocks and never waits for a consumer: a ring that is full loses
    /// the whole block, which is counted for that ring and logged. Messages
    /// from the control side are applied first, so consumers are added and
    /// removed between blocks.
    pub fn copy_block(&mut self, block: &[Complex32]) {
        self.apply_commands();
        for slot in &mut self.slots {
            // A block is copied whole or not at all, so that a consumer never
            // receives a fragment of one. Only the consumer frees space in a
            // ring, and it never takes more space than it frees, so the room
            // seen here is still there when the block is copied.
            let written = if slot.producer.vacant_len() >= block.len() {
                slot.producer.push_slice(block)
            } else {
                0
            };
            let lost = block.len() - written;
            if lost > 0 {
                slot.lost.fetch_add(lost as u64, Ordering::Relaxed);
                self.total_lost.fetch_add(lost as u64, Ordering::Relaxed);
                slot.dropped_blocks += 1;
                if !slot.lagging {
                    slot.lagging = true;
                    tracing::warn!(
                        event = "fanout_consumer_lagging",
                        consumer_id = slot.id.0,
                        samples_dropped = lost as u64,
                        samples_lost_total = slot.lost.load(Ordering::Relaxed),
                        block_size_samples = block.len(),
                        "a consumer is not keeping up; its blocks are being dropped",
                    );
                } else if slot.dropped_blocks % LAG_REPORT_BLOCKS == 0 {
                    tracing::info!(
                        event = "fanout_consumer_lagging",
                        consumer_id = slot.id.0,
                        samples_lost_total = slot.lost.load(Ordering::Relaxed),
                        blocks_dropped = slot.dropped_blocks,
                        "a consumer is still not keeping up",
                    );
                }
            } else if slot.lagging {
                slot.lagging = false;
                slot.dropped_blocks = 0;
                tracing::info!(
                    event = "fanout_consumer_caught_up",
                    consumer_id = slot.id.0,
                    samples_lost_total = slot.lost.load(Ordering::Relaxed),
                    "a consumer is keeping up again",
                );
            }
        }
    }

    /// Apply the messages the control side has sent since the last block.
    fn apply_commands(&mut self) {
        loop {
            let command = match self.commands.try_recv() {
                Ok(command) => command,
                Err(_) => return,
            };
            match command {
                Command::Add { id, producer, lost } => {
                    tracing::info!(event = "fanout_consumer_added", consumer_id = id.0);
                    self.slots.push(Slot {
                        id,
                        producer,
                        lost,
                        lagging: false,
                        dropped_blocks: 0,
                    });
                },
                Command::Remove { id } => {
                    let Some(index) = self.slots.iter().position(|slot| slot.id == id) else {
                        continue;
                    };
                    let slot = self.slots.remove(index);
                    tracing::info!(
                        event = "fanout_consumer_removed",
                        consumer_id = id.0,
                        samples_lost_total = slot.lost.load(Ordering::Relaxed),
                    );
                    // Hand the producer end of the ring back to the control
                    // side rather than dropping it here: the ring's memory
                    // must not be released on the capture thread.
                    let producer = slot.producer;
                    let _ = self.retired.send(Retired { id, producer });
                },
            }
        }
    }
}

impl fmt::Debug for Fanout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fanout")
            .field("consumers", &self.slots.len())
            .finish_non_exhaustive()
    }
}

/// The control side of the fan-out: adds and removes consumers.
///
/// This side does no copying. It sends messages to the capture side, which
/// applies them between blocks.
pub struct FanoutControl {
    commands: flume::Sender<Command>,
    retired: flume::Receiver<Retired>,
    next_id: AtomicU64,
    total_lost: Arc<AtomicU64>,
}

impl FanoutControl {
    /// Add a consumer and return the end of its ring to read from.
    ///
    /// The consumer starts receiving with the first block the capture thread
    /// copies after this message is applied.
    ///
    /// # Errors
    ///
    /// Returns [`FanoutError::Allocation`] if the consumer's ring cannot be
    /// allocated, and [`FanoutError::CaptureStopped`] if the capture thread
    /// has stopped, so that no consumer can be registered.
    pub fn add_consumer(&self) -> Result<Consumer, FanoutError> {
        self.reap();
        let id = ConsumerId(self.next_id.fetch_add(1, Ordering::Relaxed));
        let lost = Arc::new(AtomicU64::new(0));
        let ring = Arc::new(HeapRb::<Complex32>::try_new(RING_CAPACITY_SAMPLES).map_err(
            |source| FanoutError::Allocation {
                capacity: RING_CAPACITY_SAMPLES,
                source,
            },
        )?);
        // The ring's two ends share this allocation, so the memory is
        // released when the last of them is dropped.
        let (producer, reader) = ring.split();
        self.commands
            .send(Command::Add {
                id,
                producer,
                lost: Arc::clone(&lost),
            })
            .map_err(|_| FanoutError::CaptureStopped)?;
        Ok(Consumer { id, reader, lost })
    }

    /// Remove a consumer.
    ///
    /// The consumer stops receiving at the next block the capture thread
    /// copies. Samples already in its ring can still be read.
    ///
    /// The ring's memory is released once the capture thread has applied this
    /// message and the consumer has let go of its end of the ring; see
    /// [`FanoutControl::reap`].
    ///
    /// # Errors
    ///
    /// Returns [`FanoutError::CaptureStopped`] if the capture thread has
    /// stopped, so the consumer cannot be removed.
    pub fn remove_consumer(&self, id: ConsumerId) -> Result<(), FanoutError> {
        self.reap();
        self.commands
            .send(Command::Remove { id })
            .map_err(|_| FanoutError::CaptureStopped)?;
        // The capture side applies the removal between blocks, so this ring
        // is not back yet. Reaping here still releases the rings of earlier
        // removals.
        self.reap();
        Ok(())
    }

    /// Samples dropped across every consumer since the fan-out was created.
    pub fn total_samples_lost(&self) -> u64 {
        self.total_lost.load(Ordering::Relaxed)
    }

    /// Release the rings of consumers that have been removed.
    ///
    /// The capture thread hands a removed ring back rather than freeing it, so
    /// the memory is released here, on the control side. The other methods
    /// call this for you; call it directly if consumers are removed and
    /// nothing else happens for a while.
    ///
    /// The hand-back is not immediate: the capture thread only returns a ring
    /// once it has applied the removal, which it does between blocks. A ring
    /// removed just now is therefore released by the next call to this
    /// method, not by the removal itself. A lone removal keeps its ring until
    /// something else asks for a reap, so a caller that removes a consumer
    /// and then waits should call this method itself.
    pub fn reap(&self) {
        while let Ok(Retired { id, producer }) = self.retired.try_recv() {
            tracing::debug!(
                event = "fanout_consumer_released",
                consumer_id = id.0,
                "a removed consumer's ring has been released"
            );
            drop(producer);
        }
    }
}

impl fmt::Debug for FanoutControl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FanoutControl")
            .field("total_samples_lost", &self.total_samples_lost())
            .finish_non_exhaustive()
    }
}

/// Why a consumer could not be added or removed.
#[derive(Debug, thiserror::Error)]
pub enum FanoutError {
    /// The consumer's ring could not be allocated.
    #[error("could not allocate a ring of {capacity} samples")]
    Allocation {
        capacity: usize,
        #[source]
        source: CreateError,
    },
    /// The capture thread has stopped, so consumers cannot be added or removed.
    #[error("the capture thread has stopped")]
    CaptureStopped,
}
