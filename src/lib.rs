#![doc = include_str!("../Readme.md")]

pub mod async_object;
pub mod async_service;
pub mod errors;
pub mod multi_part;
pub mod object;
pub mod oss;
pub mod prelude;
pub mod service;

mod auth;
mod auth_v4;
mod utils;

#[cfg(test)]
mod tests;
