//! 誰能用哪條通道，只在這裡改。/ The one place that changes who may use which tunnel.

mod actor;
mod apply;
mod lines;
mod permit;
mod rules;
#[cfg(test)]
pub(crate) mod samples;
mod timeline;
mod world;

pub use actor::{Actor, Via};
pub use apply::{Change, MemberEdit, Unfit, NEW_SHARE};
pub use lines::{lines, Line, Shift};
pub use permit::AccessTx;
pub use rules::{judge, Refusal};
pub use timeline::{Access, Accounts, Timeline};
pub use world::{Account, Decision, Group, Person, Raise, Row, Share, Tunnel, World};
#[cfg(test)]
pub(crate) use rules::tests as rule_tests;
