#![no_std]

extern crate alloc;

mod diff;
mod error_text;
pub mod guard;
pub mod plan;
pub mod script;

#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
struct Readme;
