//! Bounded display input. Successful decoding grants no execution or source authority.
use crate::domain::policy::content_hash;
use anyhow::{Result, ensure};
use serde::{
    Deserialize, Serialize,
    de::{self, DeserializeOwned, MapAccess, SeqAccess, Visitor},
};
use serde_json::Value;
use std::{fmt, fs::File, io::Read, path::Path};

const FILE_BYTES: usize = 128 * 1024 * 1024;
const INPUT_BYTES: usize = 2 * 1024 * 1024 * 1024;
const WORKSPACE_BYTES: usize = 128 * 1024 * 1024;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Envelope<T> {
    pub(super) version: String,
    pub(super) kind: String,
    pub(super) payload: T,
    pub(super) response_hash: String,
}
#[derive(Default)]
pub(super) struct Reader {
    received: usize,
    content_hash: String,
}
impl Reader {
    pub(super) fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub(super) fn read<T: DeserializeOwned + Serialize>(
        &mut self,
        path: &Path,
        kind: &str,
        retained: usize,
    ) -> Result<Envelope<T>> {
        let workspace = WORKSPACE_BYTES
            .checked_sub(retained)
            .ok_or_else(|| anyhow::anyhow!("comparison_report_workspace"))?;
        // File buffer, canonical input, hash encoding and decoded representation
        // share one allowance; no per-model or per-page independent workspace.
        let limit = FILE_BYTES
            .min(INPUT_BYTES.saturating_sub(self.received))
            .min(workspace / 4);
        let before = std::fs::metadata(path)?;
        ensure!(
            before.is_file() && before.len() <= limit as u64,
            "comparison_report_input_limit"
        );
        let file = File::open(path)?;
        let opened = file.metadata()?;
        ensure!(
            opened.is_file() && opened.len() <= limit as u64,
            "comparison_report_input_limit"
        );
        let mut bytes = Vec::with_capacity(limit + 1);
        file.take((limit + 1) as u64).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= limit, "comparison_report_input_limit");
        self.received += bytes.len();
        {
            // Only canonical integrity uses a dynamic tree. Public input shapes
            // below remain named and cannot reconstruct private execution objects.
            let raw: StrictValue = serde_json::from_slice(&bytes)?;
            let object = raw
                .0
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("comparison_report_envelope"))?;
            ensure!(
                object.len() == 4 && object.contains_key("payload"),
                "comparison_report_envelope"
            );
            ensure!(
                object.get("version").and_then(Value::as_str) == Some("m4-comparison-read-v1")
                    && object.get("kind").and_then(Value::as_str) == Some(kind),
                "comparison_report_version_or_kind"
            );
            let hash = content_hash(&(&object["version"], &object["kind"], &object["payload"]))?;
            ensure!(
                object.get("response_hash").and_then(Value::as_str) == Some(hash.as_str()),
                "comparison_report_response_hash"
            );
        }
        let decoded: Envelope<T> = serde_json::from_slice(&bytes)?;
        ensure!(
            decoded.response_hash
                == content_hash(&(&decoded.version, &decoded.kind, &decoded.payload))?,
            "comparison_report_shape_changed"
        );
        self.content_hash = content_hash(&(
            "m4-comparison-report-input-v1",
            &self.content_hash,
            &decoded.kind,
            &decoded.response_hash,
        ))?;
        Ok(decoded)
    }
}

struct StrictValue(Value);
impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D: de::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor)
    }
}
struct StrictVisitor;
impl<'de> Visitor<'de> for StrictVisitor {
    type Value = StrictValue;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON without duplicate object keys")
    }
    fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<Self::Value, E> {
        Ok(StrictValue(Value::Bool(v)))
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Self::Value, E> {
        Ok(StrictValue(v.into()))
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Self::Value, E> {
        Ok(StrictValue(v.into()))
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<Self::Value, E> {
        serde_json::Number::from_f64(v)
            .map(|n| StrictValue(Value::Number(n)))
            .ok_or_else(|| E::custom("nonfinite JSON number"))
    }
    fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Self::Value, E> {
        Ok(StrictValue(v.into()))
    }
    fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<Self::Value, E> {
        Ok(StrictValue(v.into()))
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
        Ok(StrictValue(Value::Null))
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
        Ok(StrictValue(Value::Null))
    }
    fn visit_seq<A: SeqAccess<'de>>(
        self,
        mut seq: A,
    ) -> std::result::Result<Self::Value, A::Error> {
        let mut values = Vec::new();
        while let Some(StrictValue(value)) = seq.next_element()? {
            values.push(value);
        }
        Ok(StrictValue(Value::Array(values)))
    }
    fn visit_map<A: MapAccess<'de>>(
        self,
        mut map: A,
    ) -> std::result::Result<Self::Value, A::Error> {
        let mut values = serde_json::Map::new();
        while let Some((key, StrictValue(value))) = map.next_entry::<String, StrictValue>()? {
            if values.insert(key, value).is_some() {
                return Err(de::Error::custom("duplicate JSON key"));
            }
        }
        Ok(StrictValue(Value::Object(values)))
    }
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
