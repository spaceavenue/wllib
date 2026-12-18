//! IR types and helpers.

use std::path::PathBuf;

#[expect(dead_code, reason = "might add protocol docs later")]
#[derive(Debug, Clone)]
pub struct Protocol {
  pub file: PathBuf,
  pub name: String,
  pub copyright: Option<String>,
  pub description: Option<Description>,
  pub interfaces: Vec<Interface>,
}

#[derive(Debug, Clone)]
pub struct Interface {
  pub name: String,
  pub version: u32,
  pub description: Option<Description>,
  pub requests: Vec<Message>,
  pub events: Vec<Message>,
  pub enums: Vec<Enum>,
}

#[derive(Debug, Clone)]
pub struct Description {
  pub summary: String,
  pub text: String,
}

#[derive(Debug, Clone)]
pub struct Message {
  pub name: String,
  pub destructor: bool,
  pub since: Option<u32>,
  pub deprecated_since: Option<u32>,
  pub description: Option<Description>,
  pub args: Vec<Arg>,
}

#[derive(Debug, Clone)]
pub struct Arg {
  pub name: String,
  pub ty: Type,
  pub interface: Option<String>,
  pub summary: Option<String>,
  pub allow_null: bool,
  pub enum_: Option<EnumRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
  Int,
  Uint,
  Fixed,
  String,
  Array,
  Object,
  NewId,
  Fd,
}

#[derive(Debug, Clone)]
pub struct Enum {
  pub name: String,
  pub since: Option<u32>,
  pub description: Option<Description>,
  pub entries: Vec<Entry>,
  pub bitfield: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumRef {
  pub interface: Option<String>,
  pub name: String,
}

#[derive(Debug, Clone)]
pub struct Entry {
  pub name: String,
  pub val: u32,
  pub since: Option<u32>,
  pub summary: Option<String>,
  pub description: Option<Description>,
}
