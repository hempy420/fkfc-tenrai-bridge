use super::*;

#[test]
fn kept_lines_are_plain_and_the_oldest_go_first() {
    let sink = LogSink::default();
    sink.set_console(false);
    for number in 0..KEPT_LINES + 5 {
        let mut writer = sink.writer();
        writeln!(writer, "\u{1b}[32mINFO\u{1b}[0m line {number}").unwrap();
    }
    let lines = sink.lines(3);
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[2], format!("INFO line {}", KEPT_LINES + 4));
    assert_eq!(sink.lines(usize::MAX).len(), KEPT_LINES);
    assert_eq!(sink.lines(usize::MAX)[0], "INFO line 5");
}

#[test]
fn control_characters_never_reach_a_kept_line() {
    assert_eq!(plain("a\u{7}b\u{1b}[1;31mc\u{1b}[0m\td\r\n"), "abc d\n");
}
