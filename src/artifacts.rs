// Bounded local exports. Never evaluate user-supplied markup or spreadsheet formulas.
use crate::{tools::notice, *};
pub fn make(cmd: &str, text: &str) -> Result<(&'static str, Vec<u8>)> {
    if text.trim().is_empty() || text.len() > 12000 {
        return Err(notice(
            "Give me 1–12000 bytes of text, or say “export PDF last answer”.",
        ));
    }
    match cmd {
        "!report" => Ok(("report.md", text.as_bytes().to_vec())),
        "!sheet" => {
            let mut csv = String::new();
            for line in text.split(['\n', ';']).filter(|l| !l.trim().is_empty()) {
                for (i, v) in line.trim_matches('|').split([',', '|', '\t']).enumerate() {
                    if i > 0 {
                        csv.push(',')
                    }
                    csv.push('"');
                    let field = v.trim();
                    if field.starts_with(['=', '+', '-', '@']) && field.parse::<f64>().is_err() {
                        csv.push('\'')
                    }
                    csv.push_str(&field.replace('"', "\"\""));
                    csv.push('"');
                }
                csv.push_str("\r\n");
            }
            Ok(("sheet.csv", csv.into_bytes()))
        }
        "!chart" => {
            let bad = || {
                notice(
                    "Try “make a chart of Mon 10, Tue 14, Wed 12”. Use up to 20 nonnegative values.",
                )
            };
            let mut rows = vec![];
            let mut max = 0.0_f64;
            for item in text.split([',', '\n', ';']) {
                let (label, number) = item.trim().rsplit_once([' ', ':', '=']).ok_or_else(bad)?;
                let n = number
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 1e12)
                    .ok_or_else(bad)?;
                if label.is_empty() || label.chars().count() > 24 || rows.len() >= 20 {
                    return Err(bad());
                }
                max = max.max(n);
                rows.push((label.trim_end_matches(':'), n));
            }
            if max <= 0.0 {
                return Err(bad());
            }
            let h = rows.len() * 42 + 58;
            let mut svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="820" height="{h}" font-family="sans-serif" font-size="15" fill="#19274a"><rect width="100%" height="100%" fill="white"/>"##
            );
            for (i, (label, n)) in rows.iter().enumerate() {
                let y = 26 + i * 42;
                let width = 400.0 * (n / max);
                let label = label
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                svg.push_str(&format!(r##"<g transform="translate(18 {y})"><text y="18">{label}</text><rect x="245" width="{width}" height="24" rx="4" fill="#475edc"/><text x="665" y="18">{n}</text></g>"##));
            }
            Ok(("chart.svg", format!("{svg}</svg>").into_bytes()))
        }
        "!pdf" => Ok(("report.pdf", pdf(text)?)),
        _ => Err(notice("Unsupported format.")),
    }
}

fn pdf(text: &str) -> Result<Vec<u8>> {
    let clean = text
        .replace(['“', '”'], "\"")
        .replace(['‘', '’'], "'")
        .replace(['–', '—'], "-")
        .replace(['•', '·'], "*")
        .replace('…', "...")
        .replace('\t', "    ");
    if !clean.is_ascii() {
        return Err(notice(
            "PDF supports English text. Use “export report” to preserve Unicode.",
        ));
    }
    let mut lines = Vec::new();
    for line in clean.lines() {
        if line.is_empty() {
            lines.push(String::new())
        }
        for part in line.as_bytes().chunks(84) {
            lines.push(
                std::str::from_utf8(part)?
                    .replace('\\', "\\\\")
                    .replace('(', "\\(")
                    .replace(')', "\\)"),
            );
        }
    }
    if lines.len() > 500 {
        return Err(notice("Shorten the document to ten pages."));
    }
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        String::new(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".into(),
    ];
    let mut kids = String::new();
    for (i, chunk) in lines.chunks(50).enumerate() {
        let page = objects.len() + 1;
        kids.push_str(&format!("{page} 0 R "));
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",page+1));
        let mut stream = format!(
            "BT /F1 12 Tf 48 748 Td (BREEZY   /   REPORT    {}) Tj 0 -32 Td /F1 10 Tf 13 TL\n",
            i + 1
        );
        for line in chunk {
            stream.push_str(&format!("({line}) Tj T*\n"));
        }
        stream.push_str("ET\n");
        objects.push(format!(
            "<< /Length {} >>\nstream\n{stream}endstream",
            stream.len()
        ));
    }
    objects[1] = format!(
        "<< /Type /Pages /Kids [{kids}] /Count {} >>",
        lines.len().div_ceil(50)
    );
    let mut file = "%PDF-1.4\n".to_string();
    let size = objects.len() + 1;
    let mut offsets = format!("xref\n0 {size}\n0000000000 65535 f \n");
    for (i, obj) in objects.iter().enumerate() {
        offsets.push_str(&format!("{:010} 00000 n \n", file.len()));
        file.push_str(&format!("{} 0 obj\n{obj}\nendobj\n", i + 1));
    }
    file.push_str(&format!(
        "{offsets}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
        file.len()
    ));
    Ok(file.into_bytes())
}
