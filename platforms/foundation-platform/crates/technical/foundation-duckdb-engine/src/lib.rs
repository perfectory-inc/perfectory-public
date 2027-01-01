//! The `DuckDB` a process opens, sized by what runs it, and the two measures it is sized by.
//!
//! It knows no table, no lane and no store: the lanes' stages and the data API open theirs here, so neither is built
//! again for the other's code.

pub mod engine;
pub mod free_space;
pub mod process_memory;
