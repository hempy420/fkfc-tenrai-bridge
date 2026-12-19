use super::*;
use serde_json::json;

fn file(args: &[&str]) -> (SettingsFile, PathBuf) {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let folder = std::env::temp_dir().join(format!(
        "fkfc-settings-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("bridge.json");
    let mut all = vec![OsString::from("fkfc-tenrai-bridge")];
    all.extend(args.iter().map(OsString::from));
    (SettingsFile::new(path.clone(), all), path)
}

fn changes(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

fn value(file: &SettingsFile, key: &str) -> ItemView {
    file.view()
        .unwrap()
        .into_iter()
        .find(|item| item.key == key)
        .unwrap()
}

#[test]
fn every_setting_is_an_option_of_the_program() {
    let command = Cli::command();
    for item in &ITEMS {
        let arg = command
            .get_arguments()
            .find(|arg| arg.get_long() == Some(item.key))
            .unwrap_or_else(|| panic!("{} is not an option", item.key));
        assert_eq!(
            !arg.get_action().takes_values(),
            item.kind == Kind::Switch,
            "{}",
            item.key
        );
    }
    for secret in ["admin-password-file", "password-file", "tls-key", "config"] {
        assert!(ITEMS.iter().all(|item| item.key != secret), "{secret}");
    }
}

#[test]
fn a_change_is_saved_and_shown_and_asks_for_a_restart() {
    let (file, path) = file(&[]);
    assert_eq!(value(&file, "start-difficulty").text(), "1048576");
    assert!(!file.restart_needed());
    file.apply(&changes(
        json!({"start-difficulty": "5000", "autoban": true}),
    ))
    .unwrap();
    assert_eq!(value(&file, "start-difficulty").text(), "5000");
    assert_eq!(value(&file, "autoban").value, Value::Bool(true));
    assert!(file.restart_needed());
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["start-difficulty"], "5000");
    // An empty text goes back to the default.
    file.apply(&changes(json!({"start-difficulty": " "})))
        .unwrap();
    assert_eq!(value(&file, "start-difficulty").text(), "1048576");
}

#[test]
fn a_wrong_change_is_refused_with_the_reason_and_nothing_is_saved() {
    let (file, path) = file(&[]);
    file.apply(&changes(json!({"min-difficulty": "100"})))
        .unwrap();
    let before = std::fs::read_to_string(&path).unwrap();
    for (change, reason) in [
        (json!({"dev-fee-percent": "9"}), "developer fee"),
        (json!({"start-difficulty": "many"}), "start-difficulty"),
        (json!({"max-clients": "0"}), "max-clients"),
        (json!({"listen": "192.168.1.50:28720"}), "plain listener"),
        (
            json!({"listen": "8.8.8.8:28720", "plain-lan": true}),
            "public",
        ),
        (
            json!({"admin-password-file": "/etc/passwd"}),
            "not a setting",
        ),
        (json!({"tag": "--public"}), "does not take"),
        (json!({"autoban": "yes"}), "on or off"),
    ] {
        let error = file.apply(&changes(change.clone())).unwrap_err();
        assert!(error.contains(reason), "{change}: {error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "{change}");
    }
    assert!(!path.with_extension("json.new").exists());
}

#[test]
fn a_list_takes_commas_or_lines_and_a_plain_lan_port_passes_with_its_switch() {
    let (file, _) = file(&[]);
    file.apply(&changes(json!({
        "listen": "192.168.1.50:28720",
        "plain-lan": true,
        "allow": "192.168.1.0/24, 10.0.0.0/8\n127.0.0.1"
    })))
    .unwrap();
    assert_eq!(
        value(&file, "allow").value,
        json!(["192.168.1.0/24", "10.0.0.0/8", "127.0.0.1"])
    );
    file.apply(&changes(json!({"allow": []}))).unwrap();
    assert_eq!(value(&file, "allow").value, json!([]));
}

#[test]
fn an_option_on_the_command_line_is_locked() {
    let (file, _) = file(&[
        "--start-difficulty",
        "777",
        "--autoban",
        "-l",
        "127.0.0.1:1",
    ]);
    let start = value(&file, "start-difficulty");
    assert!(start.locked);
    assert_eq!(start.text(), "777");
    assert!(value(&file, "autoban").locked);
    assert_eq!(value(&file, "autoban").value, Value::Bool(true));
    assert_eq!(value(&file, "listen").value, json!(["127.0.0.1:1"]));
    assert!(!value(&file, "min-difficulty").locked);
    let error = file
        .apply(&changes(json!({"start-difficulty": "5"})))
        .unwrap_err();
    assert!(error.contains("command line"), "{error}");
}
