//! Measure before allocating a JSON tree. Both passes use the pinned serde_json parser.
use super::{
    OBJECT_NODE_BYTES, OBJECT_NODE_MIN_ENTRIES, RegistrationSourceCheck, Result, SCRATCH, Value,
    conflict, space,
};
use crate::application::{error::AppError, history_inputs::capacity};
use serde::de::{DeserializeSeed, Error, MapAccess, SeqAccess, Visitor};
use std::fmt;

pub(crate) fn decode(
    text: &String,
    reserved: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<Value> {
    let held = measure(text, reserved, check)?;
    allocate(text, held, check)
}

/// Decode one tree for callers that hash/verify by reference. They must separately
/// admit any later typed conversions, indexes or output together with this tree.
/// Full document normalization continues using `decode` and its three-tree allowance.
pub(crate) fn decode_single_tree(
    text: &String,
    reserved: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<Value> {
    let held = measure_with(text, reserved, Admission::SingleTree, check)?;
    allocate(text, held, check)
}

fn allocate(text: &str, held: usize, check: RegistrationSourceCheck<'_>) -> Result<Value> {
    check()?;
    let value: Value =
        serde_json::from_str(text).map_err(|_| conflict("validation_preparation_document_json"))?;
    // Guard pinned allocator assumptions as well as malformed future decoder changes.
    if super::tree_space(&value, check)? > held {
        return Err(capacity("validation_preparation_decode_allocation").into());
    }
    Ok(value)
}

fn measure(text: &String, reserved: usize, check: RegistrationSourceCheck<'_>) -> Result<usize> {
    measure_with(text, reserved, Admission::DocumentVerification, check)
}

#[derive(Clone, Copy)]
enum Admission {
    DocumentVerification,
    SingleTree,
}

fn measure_with(
    text: &String,
    reserved: usize,
    admission: Admission,
    check: RegistrationSourceCheck<'_>,
) -> Result<usize> {
    // Owned input, up to twice its length for escaped-string parser scratch, plus
    // two encoded workspaces for the subsequent full document verification.
    let base = space(&[
        reserved,
        text.capacity(),
        text.len(),
        text.len(),
        text.len(),
        text.len(),
        SCRATCH,
    ])?;
    let mut meter = Meter {
        held: 0,
        base,
        admission,
        check,
        error: None,
    };
    let mut parser = serde_json::Deserializer::from_str(text);
    let result = Node(&mut meter).deserialize(&mut parser);
    if let Some(error) = meter.error {
        return Err(error);
    }
    result
        .and_then(|()| parser.end())
        .map_err(|_| conflict("validation_preparation_document_json"))?;
    check()?;
    Ok(meter.held)
}

struct Meter<'a> {
    held: usize,
    base: usize,
    admission: Admission,
    check: RegistrationSourceCheck<'a>,
    error: Option<AppError>,
}
impl Meter<'_> {
    fn charge<E: Error>(&mut self, bytes: usize) -> std::result::Result<(), E> {
        let result = (self.check)().and_then(|()| {
            self.held = space(&[self.held, bytes])?;
            match self.admission {
                Admission::DocumentVerification => {
                    space(&[self.base, self.held, self.held, self.held])
                }
                Admission::SingleTree => space(&[self.base, self.held]),
            }
            .map(|_| ())
        });
        result.map_err(|error| {
            self.error = Some(error);
            E::custom("validation preparation decode interrupted")
        })
    }
}
struct Node<'a, 'b>(&'a mut Meter<'b>);
impl<'de> DeserializeSeed<'de> for Node<'_, '_> {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        self.0.charge(std::mem::size_of::<Value>())?;
        d.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Node<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("bounded exact JSON")
    }
    fn visit_unit<E: Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_bool<E: Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_str<E: Error>(self, value: &str) -> std::result::Result<(), E> {
        self.0.charge(value.len())
    }
    // No float visitor: decimal facts in these documents are exact strings.
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        let mut count = 0usize;
        let mut slots = 0usize;
        while seq.next_element_seed(Node(self.0))?.is_some() {
            count += 1;
            if count > slots {
                let next = if slots == 0 { 4 } else { slots * 2 };
                self.0
                    .charge((next - slots) * std::mem::size_of::<Value>())?;
                slots = next;
            }
        }
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        // Same conservative BTree bound as tree_space. Counting duplicate keys only
        // overestimates the final Value; no map or key allocation is needed in this pass.
        self.0.charge(OBJECT_NODE_BYTES)?;
        let mut count = 0usize;
        while map.next_key_seed(Key(self.0))?.is_some() {
            count += 1;
            if count.is_multiple_of(OBJECT_NODE_MIN_ENTRIES) {
                self.0.charge(OBJECT_NODE_BYTES)?;
            }
            map.next_value_seed(Node(self.0))?;
        }
        Ok(())
    }
}
struct Key<'a, 'b>(&'a mut Meter<'b>);
impl<'de> DeserializeSeed<'de> for Key<'_, '_> {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_str(self)
    }
}
impl Visitor<'_> for Key<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON key")
    }
    fn visit_str<E: Error>(self, value: &str) -> std::result::Result<(), E> {
        self.0.charge(value.len())
    }
}

#[cfg(test)]
#[path = "validation_preparation_document_decode_tests.rs"]
mod tests;
