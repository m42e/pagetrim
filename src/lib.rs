//! Pagetrim: crop the pages of a PDF file, one or many areas per page.

pub mod app;
pub mod crops;
mod document;
pub mod editor;
pub mod geometry;
pub mod page_group;
pub mod pdf;
pub mod ratio;
pub mod render;
mod repair;
mod theme;
pub mod settings;
