// SPDX-License-Identifier: GPL-3.0-or-later
//! Freedesktop `.menu` file parsing (the format Cinnamon/GNOME menus use).
//!
//! Supports the subset needed to read real menu definitions: `<Menu>`
//! elements with `id`/`title` attributes, `<Name>`/`<Directory>`/
//! `<AppDir>`/`<DirectoryDir>`/`<MergeDir>` text children, nested
//! `<Menu>` submenus, `<Include>`/`<Exclude>` rules (`<All/>`,
//! `<None/>`, `<Category>`), `<OnlyUnallocated/>`, `<NotDeleted/>`,
//! `<Deleted/>`, `<Separator/>`, `<Move>`, `<Alias>`, `<DefaultLayout>`,
//! XML comments, processing instructions and DOCTYPE.

use std::fmt;

/// A parsed rule inside `<Include>`/`<Exclude>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    /// `<All/>` — match every entry.
    All,
    /// `<None/>` — match nothing.
    None,
    /// `<Category>cat</Category>` — match by category.
    Category(String),
    /// `<Filename>foo.desktop</Filename>` — match by desktop-file id.
    Filename(String),
    /// `<And>...</And>` — all sub-rules must match.
    And(Vec<Rule>),
    /// `<Or>...</Or>` — any sub-rule may match.
    Or(Vec<Rule>),
    /// `<Not>...</Not>` — negation.
    Not(Box<Rule>),
    /// Any other element; tag and inner text preserved.
    Other { tag: String, text: String },
}

/// One child of a `<Menu>` element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    /// Nested `<Menu>` submenu.
    Submenu(MenuFile),
    /// `<Include>` rule.
    Include(Rule),
    /// `<Exclude>` rule.
    Exclude(Rule),
    /// `<OnlyUnallocated/>`.
    OnlyUnallocated,
    /// `<NotDeleted/>`.
    NotDeleted,
    /// `<Deleted/>`.
    Deleted,
    /// `<Separator/>`.
    Separator,
    /// `<Move><Old>..</Old><New>..</New></Move>`.
    Move { old: String, new: String },
    /// `<Alias><Old>..</Old><New>..</New></Alias>`.
    Alias { old: String, new: String },
    /// `<DefaultLayout>` layout spec text.
    DefaultLayout(String),
    /// Any unrecognized element, preserved verbatim.
    Other { tag: String, text: String },
}

/// A parsed `.menu` file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MenuFile {
    /// `id` attribute of the root `<Menu>`.
    pub id: String,
    /// `<Name>` text (may be empty until merged with `.directory` files).
    pub name: String,
    /// `<Directory>` menu-file key.
    pub directory: String,
    /// `<AppDir>` directory containing `.desktop` files.
    pub app_dir: String,
    /// `<DirectoryDir>` directory containing `.directory` files.
    pub directory_dir: String,
    /// `<MergeDir>` directory with extra `.menu` files.
    pub merge_dir: String,
    /// Child entries in document order.
    pub children: Vec<MenuEntry>,
}

impl MenuFile {
    /// Iterate over direct child submenus.
    pub fn submenus(&self) -> impl Iterator<Item = &MenuFile> {
        self.children.iter().filter_map(|c| match c {
            MenuEntry::Submenu(m) => Some(m),
            _ => None,
        })
    }

    /// Iterate over all descendant submenus (depth-first, self excluded).
    pub fn walk(&self) -> Vec<&MenuFile> {
        let mut out = Vec::new();
        for m in self.submenus() {
            out.push(m);
            out.extend(m.walk());
        }
        out
    }
}

/// Parse errors for `.menu` files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuError {
    /// Input ended inside a tag.
    UnterminatedTag,
    /// Mismatched open/close tag.
    MismatchedTag { open: String, close: String },
    /// Malformed attribute.
    BadAttribute(String),
    /// Root element is not `<Menu>`.
    NotAMenu(String),
    /// Unexpected end of input where content was required.
    UnexpectedEof(String),
}

impl fmt::Display for MenuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnterminatedTag => write!(f, "unterminated tag"),
            Self::MismatchedTag { open, close } => {
                write!(f, "mismatched tag: <{open}> closed by </{close}>")
            }
            Self::BadAttribute(a) => write!(f, "malformed attribute: {a}"),
            Self::NotAMenu(t) => write!(f, "root element is <{t}>, expected <Menu>"),
            Self::UnexpectedEof(w) => write!(f, "unexpected end of input inside <{w}>"),
        }
    }
}

impl std::error::Error for MenuError {}

/// A lexical item produced by [`Lexer`].
#[derive(Debug, PartialEq, Eq)]
enum Tok<'a> {
    /// `<name ...>` or `</name>`.
    Open {
        name: &'a str,
        attrs: Vec<(&'a str, &'a str)>,
        self_closing: bool,
    },
    /// `</name>`.
    Close { name: &'a str },
    /// Character data (entity references unescaped).
    Text(String),
}

struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src: src.as_bytes(),
            pos: 0,
        }
    }

    fn rest(&self) -> &'a str {
        std::str::from_utf8(&self.src[self.pos..]).unwrap_or("")
    }

    /// Skip whitespace, comments, PIs and DOCTYPE.
    fn skip_misc(&mut self) {
        loop {
            let r = self.rest();
            if let Some(x) = r.strip_prefix("<!--") {
                match x.find("-->") {
                    Some(end) => self.pos += 4 + end + 3,
                    None => self.pos = self.src.len(),
                }
                continue;
            }
            if r.starts_with("<?") {
                match r.find("?>") {
                    Some(end) => self.pos += end + 2,
                    None => self.pos = self.src.len(),
                }
                continue;
            }
            if r.starts_with("<!") {
                // DOCTYPE and friends: skip to '>' (internal subsets are
                // not used in .menu files in practice).
                match r.find('>') {
                    Some(end) => self.pos += end + 1,
                    None => self.pos = self.src.len(),
                }
                continue;
            }
            let trimmed = r.trim_start();
            let skipped = r.len() - trimmed.len();
            if skipped == 0 {
                return;
            }
            self.pos += skipped;
        }
    }

    fn next(&mut self) -> Result<Option<Tok<'a>>, MenuError> {
        self.skip_misc();
        let r = self.rest();
        if r.is_empty() {
            return Ok(None);
        }
        if let Some(x) = r.strip_prefix('<') {
            if let Some(y) = x.strip_prefix('/') {
                let end = y.find('>').ok_or(MenuError::UnterminatedTag)?;
                let name = y[..end].trim();
                self.pos += 2 + end + 1;
                return Ok(Some(Tok::Close { name }));
            }
            let end = x.find('>').ok_or(MenuError::UnterminatedTag)?;
            let inner = x[..end].trim_end();
            let self_closing = inner.ends_with('/');
            let inner = inner.trim_end_matches('/').trim_end();
            let mut it = inner.splitn(2, char::is_whitespace);
            let name = it.next().unwrap_or("");
            let attrs = parse_attrs(it.next().unwrap_or(""))?;
            self.pos += 1 + end + 1;
            return Ok(Some(Tok::Open {
                name,
                attrs,
                self_closing,
            }));
        }
        let end = r.find('<').unwrap_or(r.len());
        let text = unescape(r[..end].trim());
        self.pos += end;
        if text.is_empty() {
            return self.next();
        }
        Ok(Some(Tok::Text(text)))
    }
}

fn parse_attrs(src: &str) -> Result<Vec<(&str, &str)>, MenuError> {
    let mut out = Vec::new();
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let start = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-' || b[i] == b'_') {
            i += 1;
        }
        let key = &src[start..i];
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b'=' {
            return Err(MenuError::BadAttribute(key.to_string()));
        }
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || (b[i] != b'"' && b[i] != b'\'') {
            return Err(MenuError::BadAttribute(key.to_string()));
        }
        let quote = b[i];
        i += 1;
        let vstart = i;
        while i < b.len() && b[i] != quote {
            i += 1;
        }
        if i >= b.len() {
            return Err(MenuError::BadAttribute(key.to_string()));
        }
        out.push((key, &src[vstart..i]));
        i += 1;
    }
    Ok(out)
}

fn attr<'a>(attrs: &'a [(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// Combine the rules found inside one `<Include>`/`<Exclude>`: a single
/// rule is used as-is, several are AND-ed (per the menu spec, every rule
/// in the element must match), none yields an empty `Other`.
fn combine_rules(mut rs: Vec<Rule>) -> Rule {
    match rs.len() {
        0 => Rule::Other {
            tag: String::new(),
            text: String::new(),
        },
        1 => rs.remove(0),
        _ => Rule::And(rs),
    }
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Recursive-descent parser over the token stream.
struct P<'a, 'b> {
    lx: &'b mut Lexer<'a>,
}

impl<'a, 'b> P<'a, 'b> {
    fn next(&mut self) -> Result<Option<Tok<'a>>, MenuError> {
        self.lx.next()
    }

    /// Read a text-bearing element (`<Name>text</Name>` etc.).
    fn text_element(&mut self, name: &str) -> Result<String, MenuError> {
        match self.next()? {
            Some(Tok::Text(t)) => match self.next()? {
                Some(Tok::Close { name: c }) if c == name => Ok(t),
                Some(Tok::Close { name: c }) => Err(MenuError::MismatchedTag {
                    open: name.to_string(),
                    close: c.to_string(),
                }),
                _ => Err(MenuError::UnexpectedEof(name.to_string())),
            },
            Some(Tok::Close { name: c }) => Err(MenuError::MismatchedTag {
                open: name.to_string(),
                close: c.to_string(),
            }),
            _ => Err(MenuError::UnexpectedEof(name.to_string())),
        }
    }

    /// Read an `<Old>`/`<New>` pair used by `<Move>`/`<Alias>`.
    fn old_new(&mut self, outer: &str) -> Result<(String, String), MenuError> {
        let mut old = String::new();
        let mut new = String::new();
        loop {
            match self.next()? {
                Some(Tok::Open { name: "Old", .. }) => {
                    old = self.text_element("Old")?;
                }
                Some(Tok::Open { name: "New", .. }) => {
                    new = self.text_element("New")?;
                }
                Some(Tok::Close { name }) if name == outer => return Ok((old, new)),
                Some(Tok::Close { name }) => {
                    return Err(MenuError::MismatchedTag {
                        open: outer.to_string(),
                        close: name.to_string(),
                    });
                }
                Some(_) => {}
                None => return Err(MenuError::UnexpectedEof(outer.to_string())),
            }
        }
    }

    /// Read all rule elements inside `<Include>`/`<Exclude>`/`<And>`/
    /// `<Or>` until the matching close tag.
    fn rules(&mut self, outer: &str) -> Result<Vec<Rule>, MenuError> {
        let mut out = Vec::new();
        loop {
            match self.next()? {
                Some(Tok::Open {
                    name, self_closing, ..
                }) => {
                    out.push(self.rule_one(name, self_closing, outer)?);
                }
                Some(Tok::Close { name }) if name == outer => return Ok(out),
                Some(Tok::Close { name }) => {
                    return Err(MenuError::MismatchedTag {
                        open: outer.to_string(),
                        close: name.to_string(),
                    });
                }
                Some(Tok::Text(_)) => {}
                None => return Err(MenuError::UnexpectedEof(outer.to_string())),
            }
        }
    }

    /// Parse a single rule element whose open tag was just consumed.
    fn rule_one(&mut self, name: &str, self_closing: bool, outer: &str) -> Result<Rule, MenuError> {
        match name {
            "All" => {
                if !self_closing {
                    self.expect_close("All")?;
                }
                Ok(Rule::All)
            }
            "None" => {
                if !self_closing {
                    self.expect_close("None")?;
                }
                Ok(Rule::None)
            }
            "Category" => {
                let t = if self_closing {
                    String::new()
                } else {
                    self.text_element("Category")?
                };
                Ok(Rule::Category(t))
            }
            "Filename" => {
                let t = if self_closing {
                    String::new()
                } else {
                    self.text_element("Filename")?
                };
                Ok(Rule::Filename(t))
            }
            "And" | "Or" => {
                if self_closing {
                    return Ok(if name == "And" {
                        Rule::And(Vec::new())
                    } else {
                        Rule::Or(Vec::new())
                    });
                }
                let inner = self.rules(name)?;
                Ok(if name == "And" {
                    Rule::And(inner)
                } else {
                    Rule::Or(inner)
                })
            }
            "Not" => {
                if self_closing {
                    return Ok(Rule::Not(Box::new(Rule::None)));
                }
                let inner = self.rules("Not")?;
                let r = match inner.into_iter().next() {
                    Some(r) => r,
                    None => Rule::None,
                };
                Ok(Rule::Not(Box::new(r)))
            }
            other => {
                let text = if self_closing {
                    String::new()
                } else {
                    self.skip_element(other)?
                };
                Ok(Rule::Other {
                    tag: other.to_string(),
                    text,
                })
            }
        }
        .map_err(|e| match e {
            MenuError::MismatchedTag { open, close } if open == outer => MenuError::MismatchedTag {
                open: name.to_string(),
                close,
            },
            e => e,
        })
    }

    /// Skip an arbitrary element, returning its inner text.
    fn skip_element(&mut self, name: &str) -> Result<String, MenuError> {
        let mut depth = 1usize;
        let mut text = String::new();
        loop {
            match self.next()? {
                Some(Tok::Open {
                    name: n,
                    self_closing,
                    ..
                }) => {
                    if !self_closing && n == name {
                        depth += 1;
                    } else if !self_closing {
                        // Nested different element: skip it wholesale.
                        self.skip_named(n)?;
                    }
                }
                Some(Tok::Close { name: n }) => {
                    if n == name {
                        depth -= 1;
                        if depth == 0 {
                            return Ok(text);
                        }
                    }
                }
                Some(Tok::Text(t)) => {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(&t);
                }
                None => return Err(MenuError::UnexpectedEof(name.to_string())),
            }
        }
    }

    /// Skip a named element entirely (open tag already consumed),
    /// counting depth across all nested elements.
    fn skip_named(&mut self, name: &str) -> Result<(), MenuError> {
        let mut depth = 1usize;
        loop {
            match self.next()? {
                Some(Tok::Open { self_closing, .. }) => {
                    if !self_closing {
                        depth += 1;
                    }
                }
                Some(Tok::Close { .. }) => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(());
                    }
                }
                Some(Tok::Text(_)) => {}
                None => return Err(MenuError::UnexpectedEof(name.to_string())),
            }
        }
    }

    fn expect_close(&mut self, name: &str) -> Result<(), MenuError> {
        match self.next()? {
            Some(Tok::Close { name: c }) if c == name => Ok(()),
            Some(Tok::Close { name: c }) => Err(MenuError::MismatchedTag {
                open: name.to_string(),
                close: c.to_string(),
            }),
            _ => Err(MenuError::UnexpectedEof(name.to_string())),
        }
    }

    /// Parse the children of an open `<Menu>` until `</Menu>`.
    fn menu_body(&mut self, mf: &mut MenuFile) -> Result<(), MenuError> {
        loop {
            match self.next()? {
                Some(Tok::Open {
                    name,
                    attrs,
                    self_closing,
                }) => {
                    let entry = match name {
                        "Name" => {
                            let t = if self_closing {
                                String::new()
                            } else {
                                self.text_element("Name")?
                            };
                            mf.name = t;
                            None
                        }
                        "Directory" => {
                            let t = if self_closing {
                                String::new()
                            } else {
                                self.text_element("Directory")?
                            };
                            mf.directory = t;
                            None
                        }
                        "AppDir" => {
                            let t = if self_closing {
                                String::new()
                            } else {
                                self.text_element("AppDir")?
                            };
                            mf.app_dir = t;
                            None
                        }
                        "DirectoryDir" => {
                            let t = if self_closing {
                                String::new()
                            } else {
                                self.text_element("DirectoryDir")?
                            };
                            mf.directory_dir = t;
                            None
                        }
                        "MergeDir" => {
                            let t = if self_closing {
                                String::new()
                            } else {
                                self.text_element("MergeDir")?
                            };
                            mf.merge_dir = t;
                            None
                        }
                        "Menu" => {
                            if self_closing {
                                Some(MenuEntry::Submenu(MenuFile::default()))
                            } else {
                                let mut sub = MenuFile {
                                    id: attr(&attrs, "id").unwrap_or("").to_string(),
                                    ..MenuFile::default()
                                };
                                if let Some(title) = attr(&attrs, "title") {
                                    sub.name = unescape(title);
                                }
                                self.menu_body(&mut sub)?;
                                Some(MenuEntry::Submenu(sub))
                            }
                        }
                        "Include" => {
                            if self_closing {
                                Some(MenuEntry::Include(Rule::Other {
                                    tag: String::new(),
                                    text: String::new(),
                                }))
                            } else {
                                Some(MenuEntry::Include(combine_rules(self.rules("Include")?)))
                            }
                        }
                        "Exclude" => {
                            if self_closing {
                                Some(MenuEntry::Exclude(Rule::Other {
                                    tag: String::new(),
                                    text: String::new(),
                                }))
                            } else {
                                Some(MenuEntry::Exclude(combine_rules(self.rules("Exclude")?)))
                            }
                        }
                        "OnlyUnallocated" => {
                            if !self_closing {
                                self.expect_close("OnlyUnallocated")?;
                            }
                            Some(MenuEntry::OnlyUnallocated)
                        }
                        "NotDeleted" => {
                            if !self_closing {
                                self.expect_close("NotDeleted")?;
                            }
                            Some(MenuEntry::NotDeleted)
                        }
                        "Deleted" => {
                            if !self_closing {
                                self.expect_close("Deleted")?;
                            }
                            Some(MenuEntry::Deleted)
                        }
                        "Separator" => {
                            if !self_closing {
                                self.expect_close("Separator")?;
                            }
                            Some(MenuEntry::Separator)
                        }
                        "Move" => {
                            if self_closing {
                                Some(MenuEntry::Move {
                                    old: String::new(),
                                    new: String::new(),
                                })
                            } else {
                                let (old, new) = self.old_new("Move")?;
                                Some(MenuEntry::Move { old, new })
                            }
                        }
                        "Alias" => {
                            if self_closing {
                                Some(MenuEntry::Alias {
                                    old: String::new(),
                                    new: String::new(),
                                })
                            } else {
                                let (old, new) = self.old_new("Alias")?;
                                Some(MenuEntry::Alias { old, new })
                            }
                        }
                        "DefaultLayout" => {
                            // Contains nested <Menuname>/<Separator> items.
                            let t = if self_closing {
                                String::new()
                            } else {
                                self.skip_element("DefaultLayout")?
                            };
                            Some(MenuEntry::DefaultLayout(t))
                        }
                        other => {
                            let text = if self_closing {
                                String::new()
                            } else {
                                self.skip_element(other)?
                            };
                            Some(MenuEntry::Other {
                                tag: other.to_string(),
                                text,
                            })
                        }
                    };
                    if let Some(e) = entry {
                        mf.children.push(e);
                    }
                }
                Some(Tok::Close { name: "Menu" }) => return Ok(()),
                Some(Tok::Close { name }) => {
                    return Err(MenuError::MismatchedTag {
                        open: "Menu".to_string(),
                        close: name.to_string(),
                    });
                }
                Some(Tok::Text(_)) => {}
                None => return Err(MenuError::UnexpectedEof("Menu".to_string())),
            }
        }
    }
}

/// Parse a `.menu` file into a [`MenuFile`] tree.
pub fn parse(src: &str) -> Result<MenuFile, MenuError> {
    let mut lx = Lexer::new(src);
    let mut p = P { lx: &mut lx };
    match p.next()? {
        Some(Tok::Open {
            name,
            attrs,
            self_closing,
        }) => {
            if name != "Menu" {
                return Err(MenuError::NotAMenu(name.to_string()));
            }
            let mut mf = MenuFile {
                id: attr(&attrs, "id").unwrap_or("").to_string(),
                ..MenuFile::default()
            };
            if let Some(title) = attr(&attrs, "title") {
                mf.name = unescape(title);
            }
            if !self_closing {
                p.menu_body(&mut mf)?;
            }
            Ok(mf)
        }
        Some(Tok::Close { name }) => Err(MenuError::NotAMenu(format!("/{name}"))),
        Some(Tok::Text(t)) => Err(MenuError::NotAMenu(t)),
        None => Err(MenuError::NotAMenu("<empty>".to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIMPLE: &str = r#"<?xml version="1.0"?>
<!DOCTYPE Menu PUBLIC "-//freedesktop//DTD Menu 1.0//EN"
 "http://standards.freedesktop.org/menu/dtd/menu-1.0.dtd">
<Menu>
  <Name>Applications</Name>
  <Directory>applications.menu</Directory>
  <AppDir>/usr/share/applications</AppDir>
  <DirectoryDir>/usr/share/desktop-directories</DirectoryDir>
  <DefaultLayout inline="false">
    <Menuname>File</Menuname>
    <Separator/>
    <Menuname>Quit</Menuname>
  </DefaultLayout>
  <Menu>
    <Name>Accessories</Name>
    <Directory>Accessories.directory</Directory>
    <Include>
      <Category>Utility</Category>
    </Include>
  </Menu>
  <Menu id="graphics">
    <Name>Graphics</Name>
    <Include><All/></Include>
    <Exclude><Category>Settings</Category></Exclude>
  </Menu>
</Menu>"#;

    #[test]
    fn parses_real_menu() {
        let m = parse(SIMPLE).unwrap();
        assert_eq!(m.name, "Applications");
        assert_eq!(m.directory, "applications.menu");
        assert_eq!(m.app_dir, "/usr/share/applications");
        assert_eq!(m.children.len(), 3); // DefaultLayout + 2 submenus
    }

    #[test]
    fn submenus_and_rules() {
        let m = parse(SIMPLE).unwrap();
        let subs: Vec<_> = m.submenus().collect();
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].name, "Accessories");
        assert_eq!(subs[1].id, "graphics");
        assert!(
            matches!(subs[1].children[1], MenuEntry::Exclude(Rule::Category(ref c)) if c == "Settings")
        );
        assert!(m.walk().len() == 2);
    }

    #[test]
    fn rejects_non_menu() {
        assert!(matches!(parse("<Foo/>"), Err(MenuError::NotAMenu(_))));
    }

    #[test]
    fn mismatched_tag() {
        assert!(matches!(
            parse("<Menu><Name>x</Menu>"),
            Err(MenuError::MismatchedTag { .. })
        ));
    }
}
