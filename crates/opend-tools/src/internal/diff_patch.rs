use super::*;

pub(super) fn unified_diff(
    old: &str,
    new: &str,
    old_label: &str,
    new_label: &str,
    context_lines: usize,
) -> String {
    if old == new {
        return String::new();
    }

    let old_lines = split_patch_text(old).0;
    let new_lines = split_patch_text(new).0;
    let edits = diff_edits(&old_lines, &new_lines);
    let grouped = grouped_diff_edits(&edits, context_lines);
    let mut output = format!("--- {old_label}\n+++ {new_label}\n");

    for group in grouped {
        let old_start = group
            .iter()
            .find_map(|edit| edit.old_index.map(|index| index + 1))
            .unwrap_or(1);
        let new_start = group
            .iter()
            .find_map(|edit| edit.new_index.map(|index| index + 1))
            .unwrap_or(1);
        let old_len = group.iter().filter(|edit| edit.old_index.is_some()).count();
        let new_len = group.iter().filter(|edit| edit.new_index.is_some()).count();

        output.push_str(&format!(
            "@@ -{} +{} @@\n",
            hunk_range(old_start, old_len),
            hunk_range(new_start, new_len)
        ));
        for edit in group {
            match edit.kind {
                DiffEditKind::Equal => output.push_str(&format!(" {}\n", edit.line)),
                DiffEditKind::Delete => output.push_str(&format!("-{}\n", edit.line)),
                DiffEditKind::Insert => output.push_str(&format!("+{}\n", edit.line)),
            }
        }
    }

    output
}

pub(super) fn diff_stats(diff: &str) -> (usize, usize) {
    let added = diff
        .lines()
        .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
        .count();
    let removed = diff
        .lines()
        .filter(|line| line.starts_with('-') && !line.starts_with("---"))
        .count();
    (added, removed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffEditKind {
    Equal,
    Delete,
    Insert,
}

#[derive(Clone, Debug)]
struct DiffEdit {
    kind: DiffEditKind,
    line: String,
    old_index: Option<usize>,
    new_index: Option<usize>,
}

fn diff_edits(old_lines: &[String], new_lines: &[String]) -> Vec<DiffEdit> {
    let mut lcs = vec![vec![0usize; new_lines.len() + 1]; old_lines.len() + 1];
    for old_index in (0..old_lines.len()).rev() {
        for new_index in (0..new_lines.len()).rev() {
            lcs[old_index][new_index] = if old_lines[old_index] == new_lines[new_index] {
                lcs[old_index + 1][new_index + 1] + 1
            } else {
                lcs[old_index + 1][new_index].max(lcs[old_index][new_index + 1])
            };
        }
    }

    let mut edits = Vec::new();
    let mut old_index = 0usize;
    let mut new_index = 0usize;
    while old_index < old_lines.len() || new_index < new_lines.len() {
        if old_index < old_lines.len()
            && new_index < new_lines.len()
            && old_lines[old_index] == new_lines[new_index]
        {
            edits.push(DiffEdit {
                kind: DiffEditKind::Equal,
                line: old_lines[old_index].clone(),
                old_index: Some(old_index),
                new_index: Some(new_index),
            });
            old_index += 1;
            new_index += 1;
        } else if new_index < new_lines.len()
            && (old_index == old_lines.len()
                || lcs[old_index][new_index + 1] >= lcs[old_index + 1][new_index])
        {
            edits.push(DiffEdit {
                kind: DiffEditKind::Insert,
                line: new_lines[new_index].clone(),
                old_index: None,
                new_index: Some(new_index),
            });
            new_index += 1;
        } else {
            edits.push(DiffEdit {
                kind: DiffEditKind::Delete,
                line: old_lines[old_index].clone(),
                old_index: Some(old_index),
                new_index: None,
            });
            old_index += 1;
        }
    }
    edits
}

fn grouped_diff_edits(edits: &[DiffEdit], context_lines: usize) -> Vec<Vec<DiffEdit>> {
    let changed = edits
        .iter()
        .enumerate()
        .filter_map(|(index, edit)| (edit.kind != DiffEditKind::Equal).then_some(index))
        .collect::<Vec<_>>();
    if changed.is_empty() {
        return Vec::new();
    }

    let mut ranges = Vec::<(usize, usize)>::new();
    for index in changed {
        let start = index.saturating_sub(context_lines);
        let end = (index + context_lines + 1).min(edits.len());
        if let Some((_, previous_end)) = ranges.last_mut() {
            if start <= *previous_end {
                *previous_end = (*previous_end).max(end);
                continue;
            }
        }
        ranges.push((start, end));
    }

    ranges
        .into_iter()
        .map(|(start, end)| edits[start..end].to_vec())
        .collect()
}

fn hunk_range(start: usize, len: usize) -> String {
    if len == 1 {
        start.to_string()
    } else if len == 0 {
        format!("{},0", start.saturating_sub(1))
    } else {
        format!("{start},{len}")
    }
}

#[derive(Clone, Debug)]
struct ParsedHunk {
    old_start: usize,
    old_len: usize,
    new_len: usize,
    lines: Vec<PatchLine>,
}

#[derive(Clone, Debug)]
enum PatchLine {
    Context(String),
    Remove(String),
    Add(String),
}

pub(super) fn apply_unified_patch(original: &str, patch: &str) -> Result<String, String> {
    let (original_lines, had_final_newline) = split_patch_text(original);
    let newline = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut output = original_lines.clone();
    let hunks = parse_unified_patch(patch)?;
    let mut offset = 0isize;

    for (hunk_index, hunk) in hunks.iter().enumerate() {
        let base_start = if hunk.old_start == 0 {
            0
        } else {
            hunk.old_start - 1
        };
        let start = base_start as isize + offset;
        if start < 0 {
            return Err(format!(
                "patch_conflict: hunk {} starts before beginning of file",
                hunk_index + 1
            ));
        }
        let start = start as usize;
        let old_chunk = hunk.old_lines();
        let new_chunk = hunk.new_lines();
        let end = start + old_chunk.len();

        if end > output.len() || output[start..end] != old_chunk {
            return Err(format!(
                "patch_conflict: hunk {} context mismatch at line {}",
                hunk_index + 1,
                hunk.old_start
            ));
        }

        output.splice(start..end, new_chunk.iter().cloned());
        offset += new_chunk.len() as isize - old_chunk.len() as isize;
    }

    let mut text = output.join(newline);
    if had_final_newline {
        text.push_str(newline);
    }
    Ok(text)
}

impl ParsedHunk {
    fn old_lines(&self) -> Vec<String> {
        self.lines
            .iter()
            .filter_map(|line| match line {
                PatchLine::Context(text) | PatchLine::Remove(text) => Some(text.clone()),
                PatchLine::Add(_) => None,
            })
            .collect()
    }

    fn new_lines(&self) -> Vec<String> {
        self.lines
            .iter()
            .filter_map(|line| match line {
                PatchLine::Context(text) | PatchLine::Add(text) => Some(text.clone()),
                PatchLine::Remove(_) => None,
            })
            .collect()
    }
}

fn parse_unified_patch(patch: &str) -> Result<Vec<ParsedHunk>, String> {
    let header_regex = Regex::new(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")
        .map_err(|error| format!("failed to compile patch parser: {error}"))?;
    let normalized = patch.replace("\r\n", "\n");
    let mut hunks = Vec::<ParsedHunk>::new();
    let mut current = None::<ParsedHunk>;

    for raw_line in normalized.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.starts_with("--- ") || line.starts_with("+++ ") {
            continue;
        }
        if let Some(captures) = header_regex.captures(line) {
            if let Some(hunk) = current.take() {
                validate_hunk_counts(&hunk)?;
                hunks.push(hunk);
            }
            let old_start = parse_hunk_number(&captures[1], "old start")?;
            let old_len = captures
                .get(2)
                .map(|value| parse_hunk_number(value.as_str(), "old length"))
                .transpose()?
                .unwrap_or(1);
            let new_len = captures
                .get(4)
                .map(|value| parse_hunk_number(value.as_str(), "new length"))
                .transpose()?
                .unwrap_or(1);
            current = Some(ParsedHunk {
                old_start,
                old_len,
                new_len,
                lines: Vec::new(),
            });
            continue;
        }
        if line.starts_with("\\ No newline at end of file") {
            continue;
        }

        let Some(hunk) = current.as_mut() else {
            continue;
        };
        if line.is_empty() {
            return Err("patch_parse_error: hunk line is missing a prefix".to_owned());
        }
        let body = line[1..].to_owned();
        match line.as_bytes()[0] {
            b' ' => hunk.lines.push(PatchLine::Context(body)),
            b'-' => hunk.lines.push(PatchLine::Remove(body)),
            b'+' => hunk.lines.push(PatchLine::Add(body)),
            prefix => {
                return Err(format!(
                    "patch_parse_error: unsupported hunk line prefix '{}'",
                    prefix as char
                ))
            }
        }
    }

    if let Some(hunk) = current {
        validate_hunk_counts(&hunk)?;
        hunks.push(hunk);
    }
    if hunks.is_empty() {
        return Err("patch contains no hunks".to_owned());
    }
    Ok(hunks)
}

fn parse_hunk_number(value: &str, label: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|_| format!("patch_parse_error: invalid {label}: {value}"))
}

fn validate_hunk_counts(hunk: &ParsedHunk) -> Result<(), String> {
    let old_count = hunk
        .lines
        .iter()
        .filter(|line| matches!(line, PatchLine::Context(_) | PatchLine::Remove(_)))
        .count();
    let new_count = hunk
        .lines
        .iter()
        .filter(|line| matches!(line, PatchLine::Context(_) | PatchLine::Add(_)))
        .count();
    if old_count != hunk.old_len || new_count != hunk.new_len {
        return Err(format!(
            "patch_parse_error: hunk count mismatch, header expected -{} +{} but body has -{} +{}",
            hunk.old_len, hunk.new_len, old_count, new_count
        ));
    }
    Ok(())
}

fn split_patch_text(text: &str) -> (Vec<String>, bool) {
    let normalized = text.replace("\r\n", "\n");
    let had_final_newline = normalized.ends_with('\n');
    let mut lines = normalized
        .split('\n')
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    if had_final_newline {
        lines.pop();
    }
    (lines, had_final_newline)
}

pub(super) fn truncate_text(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_owned(), false);
    }
    let half = max_bytes / 2;
    let prefix = char_boundary_prefix(text, half);
    let suffix = char_boundary_suffix(text, half);
    let omitted = text.len().saturating_sub(prefix.len() + suffix.len());
    (
        format!("{}\n... omitted {} bytes ...\n{}", prefix, omitted, suffix),
        true,
    )
}

fn char_boundary_prefix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn char_boundary_suffix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut start = text.len().saturating_sub(max_bytes);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}
