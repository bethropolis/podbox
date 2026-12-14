//! Container statistics sources (spec 14/G5).
//!
//! The primary source is the container's cgroup v2 directory — plain
//! filesystem reads, no `podman` fork per sample. Callers fall back to
//! `podman::stats_sample` when no cgroup directory is available (cgroup
//! v1/hybrid hosts, non-Linux). Sampling only happens while a command
//! runs; nothing is recorded anywhere else.

pub mod cgroup;

pub use cgroup::{CgroupSample, Pressure, PressureLevel, cpu_percent, read_sample};
