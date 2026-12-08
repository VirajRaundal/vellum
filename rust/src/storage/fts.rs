pub fn sanitize_fts5_query(raw: &str) -> Option<String> {
    let mut clauses = Vec::new();
    let mut in_quotes = false;
    let mut buf = String::new();

    for ch in raw.chars() {
        match ch {
            '"' => {
                if in_quotes {
                    let trimmed = buf.trim();
                    if !trimmed.is_empty() {
                        clauses.push(format!("\"{}\"", trimmed.replace('"', "\"\"")));
                    }
                    buf.clear();
                    in_quotes = false;
                } else {
                    flush_unquoted_tokens(&buf, &mut clauses);
                    buf.clear();
                    in_quotes = true;
                }
            }
            _ => buf.push(ch),
        }
    }

    if in_quotes {
        let trimmed = buf.trim();
        if !trimmed.is_empty() {
            clauses.push(format!("\"{}\"", trimmed.replace('"', "\"\"")));
        }
    } else {
        flush_unquoted_tokens(&buf, &mut clauses);
    }

    if clauses.is_empty() {
        None
    } else {
        Some(clauses.join(" "))
    }
}

fn flush_unquoted_tokens(segment: &str, out: &mut Vec<String>) {
    for token in segment.split_whitespace() {
        let cleaned: String = token
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '\'' || *c == '_')
            .collect();
        if !cleaned.is_empty() {
            out.push(format!("\"{}\"*", cleaned));
        }
    }
}
