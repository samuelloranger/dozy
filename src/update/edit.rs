//! Editing one service's `image:` tag in the compose files, without touching anything else.
//!
//! The file is never parsed and rewritten as YAML: comments, indentation, quotes and line endings
//! stay exactly as they were. Only the image value is replaced, then Docker Compose itself validates
//! the result before anything is recreated.

use crate::docker::Project;
use crate::i18n::{fill, s};
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::path::{Path, PathBuf};

struct Line<'a> {
    start: usize,
    text: &'a str,
}

fn split_lines(content: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut offset = 0;
    for raw in content.split_inclusive('\n') {
        let start = offset;
        offset += raw.len();
        let mut end = offset;
        if raw.ends_with('\n') {
            end -= 1;
            if end > start && content.as_bytes()[end - 1] == b'\r' {
                end -= 1;
            }
        }
        lines.push(Line { start, text: &content[start..end] });
    }
    lines
}

fn indent(text: &str) -> usize {
    text.bytes().take_while(|b| *b == b' ').count()
}

fn meaningful(text: &str) -> bool {
    let rest = text.trim_start_matches(' ');
    !rest.is_empty() && !rest.starts_with('#')
}

/// The key of a `key: value` line and the byte offset of its colon.
fn split_key(text: &str) -> Option<(&str, usize)> {
    let leading = text.len() - text.trim_start_matches(' ').len();
    let rest = &text[leading..];
    if rest.is_empty() || rest.starts_with('#') {
        return None;
    }
    let bytes = rest.as_bytes();
    if bytes[0] == b'"' || bytes[0] == b'\'' {
        let quote = bytes[0];
        let mut i = 1;
        while i < bytes.len() {
            if quote == b'\'' && bytes[i] == b'\'' && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                i += 2;
                continue;
            }
            if quote == b'"' && bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == quote {
                break;
            }
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let after = &rest[i + 1..];
        let spaces = after.bytes().take_while(|b| *b == b' ').count();
        if after[spaces..].starts_with(':') {
            return Some((&rest[..i + 1], leading + i + 1 + spaces));
        }
        return None;
    }
    let colon = rest.find(':')?;
    Some((&rest[..colon], leading + colon))
}

fn key_name(raw: &str) -> String {
    let raw = raw.trim();
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(next) = chars.next() {
                    match next {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        other => out.push(other),
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    } else if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        raw[1..raw.len() - 1].replace("''", "'")
    } else {
        raw.to_string()
    }
}

fn is_block_mapping(text: &str, colon: usize) -> bool {
    let rest = text[colon + 1..].trim();
    rest.is_empty() || rest.starts_with('#')
}

struct FoundImage {
    start: usize,
    end: usize,
    value: String,
}

/// Where the value of `image:` starts and ends on its line, without quotes or trailing comment.
fn parse_value(text: &str, colon: usize) -> Result<Option<FoundImage>> {
    let bytes = text.as_bytes();
    let mut i = colon + 1;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] == b'#' {
        return Ok(None);
    }
    let start = i;
    if bytes[i] == b'"' || bytes[i] == b'\'' {
        let quote = bytes[i];
        let mut j = i + 1;
        let mut out = String::new();
        while j < bytes.len() {
            let c = bytes[j];
            if quote == b'\'' {
                if c == b'\'' {
                    if j + 1 < bytes.len() && bytes[j + 1] == b'\'' {
                        out.push('\'');
                        j += 2;
                        continue;
                    }
                    break;
                }
                let ch = text[j..].chars().next().context("invalid UTF-8")?;
                out.push(ch);
                j += ch.len_utf8();
            } else {
                if c == b'\\' {
                    if j + 1 < bytes.len() {
                        let next = bytes[j + 1];
                        match next {
                            b'\\' => out.push('\\'),
                            b'"' => out.push('"'),
                            b'n' => out.push('\n'),
                            b't' => out.push('\t'),
                            other => {
                                out.push('\\');
                                out.push(other as char);
                            }
                        }
                        j += 2;
                        continue;
                    }
                    bail!("{}", s().err_yaml_string);
                }
                if c == b'"' {
                    break;
                }
                let ch = text[j..].chars().next().context("invalid UTF-8")?;
                out.push(ch);
                j += ch.len_utf8();
            }
        }
        if j >= bytes.len() || bytes[j] != quote {
            bail!("{}", s().err_unclosed_quote);
        }
        let remainder = text[j + 1..].trim_start_matches([' ', '\t']);
        if !remainder.is_empty() && !remainder.starts_with('#') {
            bail!("{}", s().err_unexpected_after_image);
        }
        return Ok(Some(FoundImage { start: start + 1, end: j, value: out }));
    }
    let mut end = bytes.len();
    for (idx, ch) in text[start..].char_indices() {
        if ch == '#' {
            let absolute = start + idx;
            if absolute > start && bytes[absolute - 1].is_ascii_whitespace() {
                end = absolute;
                break;
            }
        }
    }
    let value = text[start..end].trim_end();
    if value.is_empty() {
        return Ok(None);
    }
    Ok(Some(FoundImage { start, end: start + value.len(), value: value.to_string() }))
}

fn locate_image(content: &str, service: &str) -> Result<Option<FoundImage>> {
    let lines = split_lines(content);
    let Some(services_idx) = lines.iter().position(|line| {
        if indent(line.text) != 0 {
            return false;
        }
        let Some((key, colon)) = split_key(line.text) else { return false };
        key_name(key) == "services" && is_block_mapping(line.text, colon)
    }) else {
        bail!("{}", s().err_no_services_section);
    };

    let mut service_indent = None;
    let mut services_end = lines.len();
    for (i, line) in lines.iter().enumerate().skip(services_idx + 1) {
        if !meaningful(line.text) {
            continue;
        }
        let ind = indent(line.text);
        if ind == 0 {
            services_end = i;
            break;
        }
        if service_indent.is_none() {
            service_indent = Some(ind);
        }
    }
    let Some(service_indent) = service_indent else { return Ok(None) };

    let mut entry = None;
    for (i, line) in lines.iter().enumerate().take(services_end).skip(services_idx + 1) {
        if !meaningful(line.text) || indent(line.text) != service_indent {
            continue;
        }
        let Some((key, colon)) = split_key(line.text) else { continue };
        if key_name(key) == service && is_block_mapping(line.text, colon) {
            if entry.is_some() {
                bail!("{}", fill(s().err_service_twice, &[("service", service.to_string())]));
            }
            entry = Some(i);
        }
    }
    let Some(entry) = entry else { return Ok(None) };

    let mut block_end = services_end;
    for (i, line) in lines.iter().enumerate().take(services_end).skip(entry + 1) {
        if meaningful(line.text) && indent(line.text) <= service_indent {
            block_end = i;
            break;
        }
    }
    let property_indent = lines[entry + 1..block_end]
        .iter()
        .filter(|line| meaningful(line.text) && indent(line.text) > service_indent)
        .map(|line| indent(line.text))
        .next();
    let Some(property_indent) = property_indent else { return Ok(None) };

    let mut found: Option<FoundImage> = None;
    for line in &lines[entry + 1..block_end] {
        if !meaningful(line.text) || indent(line.text) != property_indent {
            continue;
        }
        let Some((key, colon)) = split_key(line.text) else { continue };
        if key_name(key) != "image" {
            continue;
        }
        if found.is_some() {
            bail!("{}", fill(s().err_several_image_keys, &[("service", service.to_string())]));
        }
        if let Some(parsed) = parse_value(line.text, colon)? {
            found = Some(FoundImage {
                start: line.start + parsed.start,
                end: line.start + parsed.end,
                value: parsed.value,
            });
        }
    }
    Ok(found)
}

/// Replaces the service's image value, which must currently be `from`.
pub(super) fn replace_image(content: &str, service: &str, from: &str, to: &str) -> Result<String> {
    let Some(found) = locate_image(content, service)? else {
        bail!("{}", fill(s().err_service_no_image, &[("service", service.to_string())]));
    };
    if found.value != from {
        bail!("{}", fill(s().err_compose_declares, &[("declared", found.value.clone()), ("expected", from.to_string())]));
    }
    if to.is_empty() || to.contains(['\n', '\r', '"', '\'', '#']) || to.chars().any(char::is_whitespace) {
        bail!("{}", s().err_invalid_image_ref);
    }
    let mut out = String::with_capacity(content.len() + to.len());
    out.push_str(&content[..found.start]);
    out.push_str(to);
    out.push_str(&content[found.end..]);
    Ok(out)
}

pub(super) fn image_value(content: &str, service: &str) -> Result<Option<String>> {
    Ok(locate_image(content, service)?.map(|found| found.value))
}

fn config_paths(project: &Project) -> Vec<PathBuf> {
    project
        .config_files
        .iter()
        .map(|file| {
            let path = Path::new(file);
            if path.is_absolute() { path.to_path_buf() } else { Path::new(&project.working_dir).join(path) }
        })
        .collect()
}

fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let metadata = std::fs::metadata(path).with_context(|| fill(s().err_reading, &[("path", path.display().to_string())]))?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("compose");
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let temporary = parent.join(format!(".{name}.dozy-{}-{nanos}.tmp", std::process::id()));
    let write = || -> Result<()> {
        let mut file = std::fs::File::create(&temporary).with_context(|| fill(s().err_writing, &[("path", temporary.display().to_string())]))?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::set_permissions(&temporary, metadata.permissions())?;
        std::fs::rename(&temporary, path).with_context(|| fill(s().err_replacing, &[("path", path.display().to_string())]))?;
        Ok(())
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Checks that the compose files can be edited for this service without writing anything.
pub(super) fn check_editable(project: &Project, service: &str, expected: &str) -> Result<()> {
    if project.config_files.is_empty() {
        bail!("{}", s().err_no_compose_file);
    }
    for path in config_paths(project).iter().rev() {
        let content = std::fs::read_to_string(path).with_context(|| fill(s().err_reading, &[("path", path.display().to_string())]))?;
        if let Some(value) = image_value(&content, service)? {
            if value == expected {
                return Ok(());
            }
            bail!("{}", fill(s().err_file_declares, &[("path", path.display().to_string()), ("declared", value.clone()), ("expected", expected.to_string())]));
        }
    }
    bail!("{}", fill(s().err_service_no_image_files, &[("service", service.to_string())]))
}

/// Makes the compose files declare `to` for that service. `from` is accepted as the current value
/// and `to` as already written, so rollback and recovery can call this more than once. Docker
/// Compose validates the result; on any surprise the file is put back byte for byte.
pub(super) async fn point(project: &Project, service: &str, from: &str, to: &str) -> Result<()> {
    if project.config_files.is_empty() {
        bail!("{}", s().err_no_compose_file);
    }
    for path in config_paths(project).iter().rev() {
        let content = std::fs::read_to_string(path).with_context(|| fill(s().err_reading, &[("path", path.display().to_string())]))?;
        let Some(value) = image_value(&content, service)? else { continue };
        if value == to {
            return Ok(());
        }
        if value != from {
            bail!("{}", fill(s().err_file_declares, &[("path", path.display().to_string()), ("declared", value.clone()), ("expected", from.to_string())]));
        }
        let updated = replace_image(&content, service, from, to)?;
        write_atomic(path, &updated)?;
        let valid = match project.declared_images().await {
            Ok(images) => images.get(service).map(String::as_str) == Some(to),
            Err(_) => false,
        };
        if valid {
            return Ok(());
        }
        if let Err(e) = write_atomic(path, &content) {
            bail!("{}", fill(s().err_compose_refused, &[("error", format!("{e:#}"))]));
        }
        bail!("{}", fill(s().err_compose_restored, &[("image", to.to_string()), ("service", service.to_string())]));
    }
    bail!("{}", fill(s().err_service_no_image_files, &[("service", service.to_string())]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_only_the_named_service_tag() {
        let content = "\
services:
  other:
    image: ghcr.io/o/other:1.0.0
  app:
    container_name: app
    # image: ghcr.io/o/app:0.0.1
    image: ghcr.io/o/app:1.0.0
    restart: unless-stopped
";
        let changed = replace_image(content, "app", "ghcr.io/o/app:1.0.0", "ghcr.io/o/app:1.1.0").unwrap();
        assert_eq!(changed, content.replace("ghcr.io/o/app:1.0.0", "ghcr.io/o/app:1.1.0"));
        assert!(changed.contains("  other:\n    image: ghcr.io/o/other:1.0.0\n"));
        assert!(changed.contains("    # image: ghcr.io/o/app:0.0.1\n"));
    }

    #[test]
    fn quotes_and_inline_comments_keep_their_style() {
        let double = "\
services:
  app:
    image: \"ghcr.io/o/app:1.0.0\" # pinned for now
";
        assert_eq!(
            replace_image(double, "app", "ghcr.io/o/app:1.0.0", "ghcr.io/o/app:2.0.0").unwrap(),
            double.replace("1.0.0", "2.0.0")
        );
        let single = "\
services:
  'app':
    image: 'ghcr.io/o/app:1.0.0'
";
        assert_eq!(
            replace_image(single, "app", "ghcr.io/o/app:1.0.0", "ghcr.io/o/app:2.0.0").unwrap(),
            single.replace("1.0.0", "2.0.0")
        );
        let unquoted = "\
services:
  app:
    image: ghcr.io/o/app:1.0.0   # keep me
";
        assert_eq!(
            replace_image(unquoted, "app", "ghcr.io/o/app:1.0.0", "ghcr.io/o/app:2.0.0").unwrap(),
            unquoted.replace("1.0.0", "2.0.0")
        );
    }

    #[test]
    fn crlf_and_no_trailing_newline_are_preserved() {
        let content = "services:\r\n  app:\r\n    image: ghcr.io/o/app:1.0.0\r\n";
        let changed = replace_image(content, "app", "ghcr.io/o/app:1.0.0", "ghcr.io/o/app:1.1.0").unwrap();
        assert_eq!(changed, "services:\r\n  app:\r\n    image: ghcr.io/o/app:1.1.0\r\n");
        let bare = "services:\n  app:\n    image: ghcr.io/o/app:1.0.0";
        assert_eq!(
            replace_image(bare, "app", "ghcr.io/o/app:1.0.0", "ghcr.io/o/app:1.1.0").unwrap(),
            "services:\n  app:\n    image: ghcr.io/o/app:1.1.0"
        );
    }

    #[test]
    fn a_different_tag_is_refused_with_what_was_found() {
        let content = "services:\n  app:\n    image: ghcr.io/o/app:9.0.0\n";
        let error = replace_image(content, "app", "ghcr.io/o/app:1.0.0", "ghcr.io/o/app:2.0.0").unwrap_err().to_string();
        assert!(error.contains("ghcr.io/o/app:9.0.0"), "{error}");
    }

    #[test]
    fn missing_service_or_image_is_refused() {
        let content = "services:\n  app:\n    build: .\n";
        assert!(locate_image(content, "app").unwrap().is_none());
        assert!(replace_image(content, "app", "a:1", "a:2").is_err());
        assert!(replace_image("services:\n  other:\n    image: a:1\n", "app", "a:1", "a:2").is_err());
        assert!(replace_image("name: x\n", "app", "a:1", "a:2").is_err());
    }

    #[test]
    fn a_duplicate_image_key_is_refused() {
        let content = "services:\n  app:\n    image: a:1\n    image: a:1\n";
        assert!(locate_image(content, "app").is_err());
    }

    #[test]
    fn a_nested_image_key_does_not_count_as_the_service_image() {
        let content = "\
services:
  app:
    labels:
      image: not-the-one
    image: ghcr.io/o/app:1.0.0
";
        assert_eq!(
            replace_image(content, "app", "ghcr.io/o/app:1.0.0", "ghcr.io/o/app:2.0.0").unwrap(),
            content.replace("1.0.0", "2.0.0")
        );
    }

    #[test]
    fn a_value_using_a_variable_is_reported_not_rewritten() {
        let content = "services:\n  app:\n    image: ${APP_IMAGE:-ghcr.io/o/app:1.0.0}\n";
        let error = replace_image(content, "app", "ghcr.io/o/app:1.0.0", "ghcr.io/o/app:2.0.0").unwrap_err().to_string();
        assert!(error.contains("${APP_IMAGE:-ghcr.io/o/app:1.0.0}"), "{error}");
    }
}
