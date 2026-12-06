use super::*;

#[test]
fn a_steady_fault_is_logged_less_and_less() {
    let mut reports = 0;
    let lines: Vec<_> = (1..=500_u64)
        .filter_map(|count| news(&mut reports, count, count - 1))
        .collect();
    assert_eq!(lines.iter().filter(|n| **n == News::Warn).count(), 5);
    assert_eq!(lines.iter().filter(|n| **n == News::Info).count(), 10);
}
