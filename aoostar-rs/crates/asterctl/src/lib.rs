// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2025 Markus Zehnder
// SPDX-FileCopyrightText: Copyright (c) 2026 cmdwedge (container and WebUI integration)

#![forbid(non_ascii_idents)]
#![deny(unsafe_code)]

pub mod cfg;
pub mod display;
pub mod font;
mod format_value;
pub mod http;
pub mod img;
pub mod render;
pub mod sensors;
pub mod web;
pub mod web_assets;

pub use format_value::*;
