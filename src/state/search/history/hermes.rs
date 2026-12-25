use super::{claude, Decoder, Provider};

// Zerus records Hermes turns in Claude's format, including its source tag.
pub(super) const DECODER: Decoder = Decoder {
    provider: Provider::HERMES,
    ..claude::DECODER
};
