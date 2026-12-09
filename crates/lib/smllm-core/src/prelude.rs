//! The `alloc` names used everywhere in the crate. `no_std` has no std
//! prelude, so every module imports this one instead (the project rules of
//! the knowledge store).

#![allow(unused_imports)] // a prelude: not every module needs every name

pub use alloc::{
    borrow::ToOwned,
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
