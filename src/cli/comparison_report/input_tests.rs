use super::*;
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
struct Display {
    amount: String,
    optional: Option<String>,
    counts: BTreeMap<String, usize>,
}
fn response(payload: Value) -> Value {
    let hash = content_hash(&("m4-comparison-read-v1", "model", &payload)).unwrap();
    serde_json::json!({"version":"m4-comparison-read-v1","kind":"model","payload":payload,"response_hash":hash})
}
struct Input(std::path::PathBuf);
impl Input {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("dx-comparison-report-input-{}", Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self) -> std::path::PathBuf {
        self.0.join("input.json")
    }
    fn write(&self, value: &Value) {
        std::fs::write(self.file(), serde_json::to_vec(value).unwrap()).unwrap();
    }
}
impl Drop for Input {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
#[test]
fn comparison_report_input_preserves_exact_values_and_rejects_canonical_shape_loss() {
    let file = Input::new();
    let original = response(
        serde_json::json!({"amount":"0.0000000000000000001","optional":null,"counts":{"positive":0}}),
    );
    file.write(&original);
    let loaded = Reader::default()
        .read::<Display>(&file.file(), "model", 0)
        .unwrap();
    assert_eq!(loaded.payload.amount, "0.0000000000000000001");
    assert!(loaded.payload.optional.is_none());
    assert_eq!(loaded.payload.counts["positive"], 0);
    assert!(
        Reader::default()
            .read::<Display>(&file.file(), "summary", 0)
            .is_err()
    );
    let mut changed = original.clone();
    changed["payload"]["amount"] = "0".into();
    file.write(&changed);
    assert!(
        Reader::default()
            .read::<Display>(&file.file(), "model", 0)
            .is_err()
    );
    file.write(&response(
        serde_json::json!({"amount":"0","counts":{"positive":0}}),
    ));
    assert!(
        Reader::default()
            .read::<Display>(&file.file(), "model", 0)
            .is_err(),
        "omitted nullable field cannot be restored silently"
    );
    file.write(&response(
        serde_json::json!({"amount":"0","optional":null,"counts":{"positive":0},"unknown":1}),
    ));
    assert!(
        Reader::default()
            .read::<Display>(&file.file(), "model", 0)
            .is_err(),
        "even ignored fields must change typed roundtrip root"
    );
    let duplicate = serde_json::to_string(&original)
        .unwrap()
        .replace("\"positive\":0", "\"positive\":1,\"positive\":0");
    std::fs::write(file.file(), duplicate).unwrap();
    assert!(
        Reader::default()
            .read::<Display>(&file.file(), "model", 0)
            .is_err(),
        "nested map duplicate must not collapse"
    );
}
#[test]
fn comparison_report_input_limits_files_total_and_shared_workspace() {
    let file = Input::new();
    file.write(&response(
        serde_json::json!({"amount":"0","optional":null,"counts":{}}),
    ));
    let n = std::fs::metadata(file.file()).unwrap().len() as usize;
    let mut reader = Reader {
        received: INPUT_BYTES - n,
        ..Default::default()
    };
    assert!(reader.read::<Display>(&file.file(), "model", 0).is_ok());
    assert_eq!(reader.received, INPUT_BYTES);
    assert!(reader.read::<Display>(&file.file(), "model", 0).is_err());
    assert!(
        Reader::default()
            .read::<Display>(&file.file(), "model", WORKSPACE_BYTES - n * 4 + 1)
            .is_err()
    );
    assert!(
        Reader::default()
            .read::<Display>(&file.0, "model", 0)
            .is_err()
    );
    File::create(file.file())
        .unwrap()
        .set_len(FILE_BYTES as u64 + 1)
        .unwrap();
    assert!(
        Reader::default()
            .read::<Display>(&file.file(), "model", 0)
            .is_err()
    );
    let fifo = file.0.join("fifo");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Reader::default()
            .read::<Display>(&fifo, "model", 0)
            .is_err()
    );
}
