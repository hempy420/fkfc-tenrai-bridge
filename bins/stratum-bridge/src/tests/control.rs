use super::*;

fn with_password(password: &str) -> Control {
    Control {
        admin: Some(digest(password)),
        ..Control::default()
    }
}

#[test]
fn without_a_password_file_the_pages_are_off() {
    let control = Control::default();
    assert!(!control.admin_enabled());
    assert_eq!(control.access(Some("anything")), Access::Off);
}

#[test]
fn only_the_right_password_opens_and_many_wrong_ones_lock() {
    let control = with_password("correct horse");
    assert_eq!(control.access(None), Access::Wrong);
    assert_eq!(control.access(Some("correct horse")), Access::Granted);
    for _ in 0..MAX_FAILURES {
        assert_eq!(control.access(Some("guess")), Access::Wrong);
    }
    assert_eq!(control.access(Some("guess")), Access::Locked);
    // Locked for everyone, the right password included, until the time is over.
    assert_eq!(control.access(Some("correct horse")), Access::Locked);
}

#[tokio::test]
async fn a_request_reaches_whoever_waits_for_it() {
    let control = Control::default();
    let waiting = tokio::spawn({
        let control = control.clone();
        async move { control.requested().await }
    });
    control.request(Stop::Restart);
    assert_eq!(waiting.await.unwrap(), Stop::Restart);
}
