use jiff::Timestamp;
use serde::{Deserialize, Deserializer, Serializer};

/// `#[serde(default)]` covers a missing field but not an explicit `null`;
/// this reads `null` as the default too.
///
/// # Errors
/// Returns a deserialization error if a non-null value cannot be read as `T`.
pub fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// An RFC 3339 timestamp, or `None` for anything else, whatever it is.
///
/// # Errors
/// Returns an error if the input cannot be read as a JSON value.
pub fn lenient_timestamp<'de, D>(deserializer: D) -> Result<Option<Timestamp>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value.as_str().and_then(|text| text.parse().ok()))
}

/// Writes a timestamp as an RFC 3339 string, or `None` as null.
///
/// # Errors
/// Returns any error from the serializer.
// Serde passes a reference to the field, which is an Option<Timestamp>.
#[allow(clippy::ref_option)]
pub fn serialize_timestamp<S: Serializer>(
    time: &Option<Timestamp>,
    out: S,
) -> Result<S::Ok, S::Error> {
    match time {
        Some(time) => out.collect_str(time),
        None => out.serialize_none(),
    }
}
