// Only `model::http` uses these serializers, so they exist only with it.
#[cfg(feature = "http")]
pub(crate) mod serialize;
