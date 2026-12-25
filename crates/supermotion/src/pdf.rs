use std::io::Write;

pub(crate) struct Page {
    pub jpeg: Vec<u8>,
    pub pixels: (u32, u32),
    pub points: (f64, f64),
}

pub(crate) fn document(pages: &[Page]) -> Vec<u8> {
    let mut pdf = Pdf { bytes: b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec(), offsets: Vec::new() };
    let kids: Vec<String> = (0..pages.len()).map(|index| format!("{} 0 R", 3 + 3 * index)).collect();
    pdf.object("<< /Type /Catalog /Pages 2 0 R >>", None);
    pdf.object(&format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()), None);
    for (index, page) in pages.iter().enumerate() {
        let first = 3 + 3 * index;
        let (width, height) = page.points;
        pdf.object(
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents {} 0 R /Resources << /XObject << /Im {} 0 R >> >> >>",
                first + 1,
                first + 2
            ),
            None,
        );
        let draw = format!("q {width} 0 0 {height} 0 0 cm /Im Do Q");
        pdf.object(&format!("<< /Length {} >>", draw.len()), Some(draw.as_bytes()));
        let (wide, high) = page.pixels;
        pdf.object(
            &format!(
                "<< /Type /XObject /Subtype /Image /Width {wide} /Height {high} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>",
                page.jpeg.len()
            ),
            Some(&page.jpeg),
        );
    }
    pdf.finish()
}

struct Pdf {
    bytes: Vec<u8>,
    offsets: Vec<usize>,
}

impl Pdf {
    fn object(&mut self, dictionary: &str, stream: Option<&[u8]>) {
        self.offsets.push(self.bytes.len());
        let _ = writeln!(self.bytes, "{} 0 obj\n{dictionary}", self.offsets.len());
        if let Some(stream) = stream {
            self.bytes.extend_from_slice(b"stream\n");
            self.bytes.extend_from_slice(stream);
            self.bytes.extend_from_slice(b"\nendstream\n");
        }
        self.bytes.extend_from_slice(b"endobj\n");
    }

    fn finish(mut self) -> Vec<u8> {
        let table = self.bytes.len();
        let size = self.offsets.len() + 1;
        let _ = write!(self.bytes, "xref\n0 {size}\n0000000000 65535 f \n");
        for offset in &self.offsets {
            // why: PDF readers expect every cross-reference entry to be exactly 20 bytes, so the space stays.
            let _ = writeln!(self.bytes, "{offset:010} 00000 n ");
        }
        let _ = write!(self.bytes, "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n");
        self.bytes
    }
}
