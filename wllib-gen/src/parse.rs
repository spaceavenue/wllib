use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use roxmltree::{Document, Node};

use crate::ir::{Arg, Description, Entry, Enum, EnumRef, Interface, Message, Protocol, Type};

/// Parse a protocol file.
pub fn parse_protocol(text: &str, file: PathBuf) -> Result<Protocol> {
  let ctx = || format!("in {}", file.display());
  let doc = Document::parse(text).with_context(ctx)?;
  let root = doc.root_element();
  if !root.has_tag_name("protocol") {
    bail!(
      "protocol root element: expected <protocol>, found <{}> ({})",
      root.tag_name().name(),
      file.display()
    );
  }
  let name = req_attr(root, "name").with_context(ctx)?.to_owned();
  let mut interfaces = Vec::new();
  for child in elements(root, "interface") {
    interfaces.push(
      parse_interface(child)
        .with_context(|| at(child))
        .with_context(ctx)?,
    );
  }
  let copyright = elements(root, "copyright")
    .next()
    .and_then(|c| c.text())
    .map(str::to_owned);
  Ok(Protocol {
    file,
    name,
    copyright,
    description: parse_desc(root),
    interfaces,
  })
}

fn parse_interface(node: Node) -> Result<Interface> {
  let mut requests = Vec::new();
  let mut events = Vec::new();
  let mut enums = Vec::new();
  for child in node.children().filter(Node::is_element) {
    match child.tag_name().name() {
      "request" => requests.push(parse_message(child).with_context(|| at(child))?),
      "event" => events.push(parse_message(child).with_context(|| at(child))?),
      "enum" => enums.push(parse_enum(child).with_context(|| at(child))?),
      "description" => {}
      other => bail!("unexpected <{other}>"),
    }
  }
  Ok(Interface {
    name: req_attr(node, "name")?.to_owned(),
    version: req_u32(node, "version")?,
    description: parse_desc(node),
    requests,
    events,
    enums,
  })
}

fn parse_message(node: Node) -> Result<Message> {
  let name = req_attr(node, "name")?.to_owned();
  let destructor = match node.attribute("type") {
    None => false,
    Some("destructor") => true,
    Some(other) => bail!("unknown message type: \"{other}\""),
  };
  let mut args = Vec::new();
  for arg in elements(node, "arg") {
    args.push(parse_arg(arg).with_context(|| at(arg))?);
  }
  Ok(Message {
    name,
    destructor,
    since: opt_u32(node, "since")?,
    deprecated_since: opt_u32(node, "deprecated-since")?,
    description: parse_desc(node),
    args,
  })
}

fn parse_arg(node: Node) -> Result<Arg> {
  let name = req_attr(node, "name")?.to_owned();
  let ty = match req_attr(node, "type")? {
    "int" => Type::Int,
    "uint" => Type::Uint,
    "fixed" => Type::Fixed,
    "string" => Type::String,
    "object" => Type::Object,
    "new_id" => Type::NewId,
    "array" => Type::Array,
    "fd" => Type::Fd,
    other => bail!("unknown type: \"{other}\""),
  };
  let allow_null = match node.attribute("allow-null") {
    None | Some("false") => false,
    Some("true") => true,
    Some(other) => bail!("bad allow-null: \"{other}\""),
  };
  let enum_ = node
    .attribute("enum")
    .map(|value| match value.split_once('.') {
      Some((interface, name)) => EnumRef {
        interface: Some(interface.to_owned()),
        name: name.to_owned(),
      },
      None => EnumRef {
        interface: None,
        name: value.to_owned(),
      },
    });
  Ok(Arg {
    name,
    ty,
    interface: node.attribute("interface").map(str::to_owned),
    summary: node.attribute("summary").map(str::to_owned),
    allow_null,
    enum_,
  })
}

fn parse_enum(node: Node) -> Result<Enum> {
  let name = req_attr(node, "name")?.to_owned();
  let bitfield = match node.attribute("bitfield") {
    None | Some("false") => false,
    Some("true") => true,
    Some(other) => bail!("bad bitfield: \"{other}\""),
  };
  let mut entries = Vec::new();
  for entry in elements(node, "entry") {
    entries.push(parse_entry(entry).with_context(|| at(entry))?);
  }
  Ok(Enum {
    name,
    since: opt_u32(node, "since")?,
    description: parse_desc(node),
    entries,
    bitfield,
  })
}

fn parse_entry(node: Node) -> Result<Entry> {
  let name = req_attr(node, "name")?.to_owned();
  Ok(Entry {
    name,
    val: req_u32(node, "value")?,
    since: opt_u32(node, "since")?,
    summary: node.attribute("summary").map(str::to_owned),
    description: parse_desc(node),
  })
}

fn parse_desc(node: Node) -> Option<Description> {
  let d = elements(node, "description").next()?;
  // A comment inside a description splits its text into several nodes, so join them all.
  let text = d
    .children()
    .filter(Node::is_text)
    .filter_map(|c| c.text())
    .collect::<String>();
  let summary = d.attribute("summary").unwrap_or_default().to_owned();
  Some(Description { summary, text })
}

fn at(node: Node) -> String {
  format!(
    "{} \"{}\"",
    node.tag_name().name(),
    node.attribute("name").unwrap_or("?")
  )
}

fn elements<'a, 'i>(node: Node<'a, 'i>, tag: &str) -> impl Iterator<Item = Node<'a, 'i>> {
  node
    .children()
    .filter(move |c| c.is_element() && c.has_tag_name(tag))
}

fn req_attr<'a>(node: Node<'a, '_>, name: &str) -> Result<&'a str> {
  node
    .attribute(name)
    .with_context(|| format!("missing attribute \"{name}\""))
}

fn req_u32(node: Node, name: &str) -> Result<u32> {
  parse_u32(req_attr(node, name)?).with_context(|| format!("attribute \"{name}\""))
}

fn opt_u32(node: Node, name: &str) -> Result<Option<u32>> {
  node
    .attribute(name)
    .map(|s| parse_u32(s).with_context(|| format!("attribute \"{name}\"")))
    .transpose()
}

fn parse_u32(s: &str) -> Result<u32> {
  let parsed = s
    .strip_prefix("0x")
    .map_or_else(|| s.parse(), |h| u32::from_str_radix(h, 16));
  parsed.with_context(|| format!("bad number: \"{s}\""))
}

#[cfg(test)]
mod tests {
  use std::fs;
  use std::path::{Path, PathBuf};

  use anyhow::Result;

  use super::*;

  /// Parse every protocol file under `root`.
  fn load_dir(root: &Path) -> Result<Vec<Protocol>> {
    let mut files = Vec::new();
    collect(root, &mut files)?;
    files.sort();
    let mut protocols = Vec::new();
    for path in files {
      let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
      let text = fs::read_to_string(&path)?;
      protocols.push(parse_protocol(&text, rel)?);
    }
    Ok(protocols)
  }

  fn collect(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(root)? {
      let path = entry?.path();
      if path.is_dir() {
        collect(&path, out)?;
      } else if path.extension().is_some_and(|e| e == "xml") {
        out.push(path);
      }
    }
    Ok(())
  }

  fn protocols_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../protocols")
  }

  fn core() -> Protocol {
    let text = fs::read_to_string(protocols_dir().join("wayland.xml")).unwrap();
    parse_protocol(&text, "wayland.xml".into()).unwrap()
  }

  fn interface<'a>(p: &'a Protocol, name: &str) -> &'a Interface {
    p.interfaces
      .iter()
      .find(|i| i.name == name)
      .unwrap_or_else(|| panic!("no interface {name}"))
  }

  fn names(messages: &[Message]) -> Vec<&str> {
    messages.iter().map(|m| m.name.as_str()).collect()
  }

  #[test]
  fn core_header() {
    let p = core();
    assert_eq!(p.name, "wayland");
    assert!(p.copyright.as_deref().unwrap().contains("Copyright"));
  }

  #[test]
  fn wl_display_messages() {
    let p = core();
    let display = interface(&p, "wl_display");
    assert_eq!(names(&display.requests), ["sync", "get_registry"]);
    assert_eq!(names(&display.events), ["error", "delete_id"]);
  }

  #[test]
  fn new_id_arg() {
    let p = core();
    let get_registry = &interface(&p, "wl_display").requests[1];
    let arg = &get_registry.args[0];
    assert_eq!(arg.ty, Type::NewId);
    assert_eq!(arg.interface.as_deref(), Some("wl_registry"));
  }

  #[test]
  fn destructor_flag() {
    let p = core();
    let surface = interface(&p, "wl_surface");
    let destroy = surface
      .requests
      .iter()
      .find(|m| m.name == "destroy")
      .unwrap();
    assert!(destroy.destructor);
  }

  #[test]
  fn enum_refs() {
    let p = core();
    // enum of another interface: `enum="wl_output.transform"`.
    let surface = interface(&p, "wl_surface");
    let set_transform = surface
      .requests
      .iter()
      .find(|m| m.name == "set_buffer_transform")
      .unwrap();
    assert_eq!(
      set_transform.args[0].enum_,
      Some(EnumRef {
        interface: Some("wl_output".into()),
        name: "transform".into()
      })
    );
    // enum of the same interface: `enum="subpixel"`.
    let output = interface(&p, "wl_output");
    let geometry = output.events.iter().find(|m| m.name == "geometry").unwrap();
    let subpixel = geometry.args.iter().find(|a| a.name == "subpixel").unwrap();
    assert_eq!(
      subpixel.enum_,
      Some(EnumRef {
        interface: None,
        name: "subpixel".into()
      })
    );
  }

  #[test]
  fn bitfield_enum() {
    let p = core();
    let seat = interface(&p, "wl_seat");
    let capability = seat.enums.iter().find(|e| e.name == "capability").unwrap();
    assert!(capability.bitfield);
  }

  #[test]
  fn where_it_went_wrong() {
    let xml = r#"<protocol name="x">
      <interface name="a" version="1">
        <request name="r"><arg name="q"/></request>
      </interface>
    </protocol>"#;
    let err = parse_protocol(xml, "x.xml".into()).unwrap_err();
    let msg = format!("{err:#}");
    for needle in [
      "x.xml",
      "interface \"a\"",
      "request \"r\"",
      "arg \"q\"",
      "type",
    ] {
      assert!(msg.contains(needle), "`{needle}` missing from: {msg}");
    }
  }

  #[test]
  fn wrong_root_is_error() {
    assert!(parse_protocol("<foo/>", "foo.xml".into()).is_err());
  }

  #[test]
  fn whole_tree_parses() {
    let protocols = load_dir(&protocols_dir()).unwrap();
    assert!(protocols.len() > 1);
    for p in &protocols {
      for i in &p.interfaces {
        assert!(i.version >= 1, "{} in {}", i.name, p.file.display());
      }
    }
  }
}
