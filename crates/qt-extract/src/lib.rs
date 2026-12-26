//! Turns a link of any site into download choices.
pub mod facebook;
pub mod finder;
pub mod instagram;
pub mod link;
pub mod media;
pub mod page;
pub mod profiles;
pub mod resolver;
pub mod sites;
pub mod sponsor;
pub mod ytdlp;

pub use link::{Found, LinkResolver};
