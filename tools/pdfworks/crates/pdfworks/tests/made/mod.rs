//! PDFs made for a test, object by object.

/// A PDF under construction: objects 1, 2, 3 ... Object 1 is the catalog and 2 the page tree.
#[derive(Clone, Default)]
pub struct Pdf(pub Vec<Vec<u8>>);

impl Pdf {
    /// Letter pages drawing `contents`, with Helvetica as /F1 (unless `resources` has fonts); `extra` goes in every
    /// page and `resources` in its resources, `catalog` in the catalog.
    pub fn new(contents: &[&str], extra: &str, resources: &str, catalog: &str) -> Pdf {
        let kids: String = (0..contents.len())
            .map(|i| format!("{} 0 R ", 4 + 2 * i))
            .collect();
        let fonts = if resources.contains("/Font") {
            ""
        } else {
            "/Font << /F1 3 0 R >>"
        };
        let mut pdf = Pdf::default();
        pdf.add(&format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"));
        pdf.add(&format!(
            "<< /Type /Pages /Kids [{kids}] /Count {} >>",
            contents.len()
        ));
        pdf.add(
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        );
        for (i, content) in contents.iter().enumerate() {
            pdf.add(&format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] {extra} \
                 /Resources << {fonts} {resources} >> /Contents {} 0 R >>",
                5 + 2 * i
            ));
            pdf.stream("", content.as_bytes());
        }
        pdf
    }

    pub fn page(content: &str) -> Pdf {
        Pdf::new(&[content], "", "", "")
    }

    pub fn add(&mut self, object: &str) -> usize {
        self.0.push(object.as_bytes().to_vec());
        self.0.len()
    }

    pub fn stream(&mut self, dict: &str, data: &[u8]) -> usize {
        self.0.push(stream(dict, data));
        self.0.len()
    }

    /// The file, called Magenta Kite.
    pub fn bytes(&self) -> Vec<u8> {
        self.bytes_with("/Info << /Title (Magenta Kite) >>")
    }

    /// The file with `trailer` in its trailer.
    pub fn bytes_with(&self, trailer: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", self.0.len() + 1);
        for (i, object) in self.0.iter().enumerate() {
            table += &format!("{:010} 00000 n \n", out.len());
            put(&mut out, i + 1, object);
        }
        let at = out.len();
        let size = self.0.len() + 1;
        out.extend(table.bytes());
        out.extend(
            format!("trailer\n<< /Size {size} /Root 1 0 R {trailer} >>\nstartxref\n{at}\n%%EOF\n")
                .bytes(),
        );
        out
    }
}

pub fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut object = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    object.extend(data);
    object.extend(b"\nendstream");
    object
}

pub fn put(out: &mut Vec<u8>, number: usize, object: &[u8]) {
    out.extend(format!("{number} 0 obj\n").bytes());
    out.extend(object);
    out.extend(b"\nendobj\n");
}
