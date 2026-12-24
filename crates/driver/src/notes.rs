//! As novidades da versão, de HTML para texto puro.

/// Desfaz `%20` e companhia. O que não for um par válido fica como veio.
pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        let digit = |offset: usize| bytes.get(index + offset).and_then(|&digit| (digit as char).to_digit(16));
        if let (b'%', Some(high), Some(low)) = (byte, digit(1), digit(2)) {
            decoded.push((high * 16 + low) as u8);
            index += 3;
        } else {
            decoded.push(byte);
            index += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Desfaz `&amp;` e companhia.
pub(crate) fn unescape(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        plain.push_str(&rest[..start]);
        rest = &rest[start..];
        let known = rest.find(';').and_then(|end| Some((entity(&rest[1..end])?, end)));
        match known {
            Some((character, end)) => {
                plain.push(character);
                rest = &rest[end + 1..];
            }
            None => {
                plain.push('&');
                rest = &rest[1..];
            }
        }
    }
    plain + rest
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = number.strip_prefix(['x', 'X']).map_or_else(|| number.parse().ok(), |hex| u32::from_str_radix(hex, 16).ok());
        return code.and_then(char::from_u32).filter(|character| !character.is_control());
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "reg" => '®',
        "trade" => '™',
        "copy" => '©',
        "bull" => '•',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "hellip" => '…',
        _ => return None,
    })
}

/// Tira as marcas de HTML e mantém as quebras de linha e os itens de lista.
pub(crate) fn plain_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        push_words(&mut text, &rest[..start]);
        rest = &rest[start..];
        let end = if rest.starts_with("<!--") { rest.find("-->").map(|end| end + 2) } else { rest.find('>') };
        // Marca que não fecha: o resto não é texto.
        let Some(end) = end else {
            rest = "";
            break;
        };
        let tag = rest[1..end].trim_start_matches('/').to_ascii_lowercase();
        match tag.split(|character: char| !character.is_ascii_alphanumeric()).next() {
            Some("li") if !rest.starts_with("</") => text.push_str("\n• "),
            Some("br" | "p" | "div" | "ul" | "ol" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6") => text.push('\n'),
            _ => {}
        }
        rest = &rest[end + 1..];
    }
    push_words(&mut text, rest);

    let mut lines: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let line = unescape(line).split_whitespace().collect::<Vec<_>>().join(" ");
        // Uma linha em branco separa assuntos; duas não dizem nada a mais, e dentro da lista nem uma.
        let is_gap = line.is_empty() || line == "•";
        if !is_gap {
            lines.push(line);
        } else if lines.last().is_some_and(|last| !last.is_empty()) {
            lines.push(String::new());
        }
    }
    let mut tidy = String::new();
    for (index, line) in lines.iter().enumerate() {
        let next_is_item = lines.get(index + 1).is_some_and(|next| next.starts_with('•'));
        if line.is_empty() && next_is_item {
            continue;
        }
        tidy.push_str(line);
        tidy.push('\n');
    }
    tidy.trim().into()
}

/// No HTML, quebra de linha solta é só um espaço.
fn push_words(text: &mut String, words: &str) {
    text.extend(words.chars().map(|character| if character.is_control() { ' ' } else { character }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notes_become_plain_text() {
        let html = percent_decode(
            "%3Cb%3EGame%20Ready%3C/b%3E%3Cbr%20/%3EDLSS%20%26amp%3B%20RTX%3Cbr%20/%3E%20%20%3Cbr%20/%3E%3Cb%3EBugs%3C/b%3E%3Cbr%3E\
             %3Cul%3E%3Cli%3EUm%20%5B1%5D%3C/li%3E%20%3Cli%3EDois%3C/li%3E%3C/ul%3E%3Cbr%3E%3Ca%20href=%22https://x%22%3ELeia%3C/a%3E.\
             %3Cp%20align=%22justify%22%3E%3Cimg%20src=%22y%22%20/%3E%3C/p%3E",
        );
        assert_eq!(plain_text(&html), "Game Ready\nDLSS & RTX\n\nBugs\n• Um [1]\n• Dois\n\nLeia.");
    }

    #[test]
    fn broken_text_is_harmless() {
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz%C3%A7%4"), "%zzç%4");
        assert_eq!(unescape("a & b &nada; &#x41;&#0;"), "a & b &nada; A&#0;");
        assert_eq!(plain_text("fim <b"), "fim");
        assert_eq!(plain_text("a<!-- <b> -->b < "), "ab");
        assert_eq!(plain_text(""), "");
    }
}
