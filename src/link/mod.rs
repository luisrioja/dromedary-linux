//! The direct connection between two devices: finding them, the encrypted channel and what goes through it.
//! Everything here follows `docs/devices.md`; who is trusted and what is done with it is in `app::links`.

pub mod net;
pub mod wire;

#[cfg(test)]
mod tests;
