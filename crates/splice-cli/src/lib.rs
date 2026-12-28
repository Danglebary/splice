pub mod brief;
pub mod cli;
pub mod exit_code;
pub mod guard;
pub mod report;

#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
struct Readme;
