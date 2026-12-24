//! What changed between two versions of a design, frame by frame.

pub struct Frame {
    pub label: String,
    pub png: Vec<u8>,
    pub region: [f32; 4],
}

pub struct Change {
    pub before: Option<Frame>,
    pub after: Option<Frame>,
}

impl Change {
    pub fn label(&self) -> &str {
        self.after.as_ref().or(self.before.as_ref()).map_or("Frame", |f| &f.label)
    }

    pub fn description(&self) -> String {
        let (Some(a), Some(b)) = (&self.before, &self.after) else { return self.label().to_owned() };
        let mut name = if a.label == b.label { b.label.clone() } else { format!("{} → {}", a.label, b.label) };
        if a.region != b.region {
            let geometry = |[x, y, w, h]: [f32; 4]| format!("({x:.1}, {y:.1}) {w:.1} × {h:.1}");
            name.push_str(&format!(" · {} → {}", geometry(a.region), geometry(b.region)));
        }
        name
    }

    pub fn kind(&self) -> &'static str {
        match (&self.before, &self.after) {
            (None, _) => "Added",
            (_, None) => "Removed",
            (Some(a), Some(b)) if a.png == b.png && a.region[2..] != b.region[2..] => "Resized",
            (Some(a), Some(b)) if a.png == b.png && a.region != b.region => "Moved",
            (Some(a), Some(b)) if a.png == b.png => "Renamed",
            _ => "Modified",
        }
    }
}

pub struct Comparison {
    pub changes: Vec<Change>,
    pub incomplete: bool,
}
