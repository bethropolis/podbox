//! Container-group checks for `podbox doctor`: this definition's
//! lifecycle artifacts (Quadlet files, memory, guest version/protocol).
//!
//! Slim dispatcher module; see `super` for the check surface. Quadlet
//! installation lives in [`quadlet`], container state in [`state`], memory in
//! [`memory`], orphaned projects/snapshots in [`orphans`], guest-side checks
//! (version, user, locale, socket) in [`guest`], and home ownership in
//! [`home`].

mod guest;
mod home;
mod memory;
mod orphans;
mod quadlet;
mod state;

pub(crate) use guest::{
    check_guest_locale, check_guest_socket, check_guest_user, check_guest_version,
};
pub(crate) use home::check_home_ownership;
pub(crate) use memory::check_memory;
pub(crate) use orphans::{check_orphaned_projects, check_orphaned_snapshots};
pub(crate) use quadlet::check_quadlet;
pub(crate) use state::check_container_state;
