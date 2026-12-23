use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Open JSON Canvas v1.0 document (compatible with Obsidian `.canvas` files).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CanvasFile {
    #[serde(default)]
    pub nodes: Vec<CanvasNode>,
    #[serde(default)]
    pub edges: Vec<CanvasEdge>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanvasNode {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanvasEdge {
    pub id: String,
    #[serde(rename = "fromNode")]
    pub from_node: String,
    #[serde(rename = "toNode")]
    pub to_node: String,
    #[serde(rename = "fromSide", default)]
    pub from_side: Option<String>,
    #[serde(rename = "toSide", default)]
    pub to_side: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl CanvasFile {
    pub fn from_json(raw: &str) -> Result<Self> {
        serde_json::from_str(raw).context("failed to parse JSON Canvas file")
    }

    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).context("failed to serialize JSON Canvas file")
    }

    /// Compute the bounding box `(min_x, min_y, width, height)` enclosing all nodes.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        if self.nodes.is_empty() {
            return (0.0, 0.0, 480.0, 320.0);
        }
        let min_x = self.nodes.iter().map(|n| n.x).fold(f32::INFINITY, f32::min);
        let min_y = self.nodes.iter().map(|n| n.y).fold(f32::INFINITY, f32::min);
        let max_x = self
            .nodes
            .iter()
            .map(|n| n.x + n.width)
            .fold(f32::NEG_INFINITY, f32::max);
        let max_y = self
            .nodes
            .iter()
            .map(|n| n.y + n.height)
            .fold(f32::NEG_INFINITY, f32::max);
        let pad = 40.0;
        (
            min_x - pad,
            min_y - pad,
            (max_x - min_x + pad * 2.0).max(320.0),
            (max_y - min_y + pad * 2.0).max(200.0),
        )
    }
}

fn anchor_point(node: &CanvasNode, side: Option<&str>) -> (f32, f32) {
    match side.unwrap_or("right") {
        "top" => (node.x + node.width / 2.0, node.y),
        "bottom" => (node.x + node.width / 2.0, node.y + node.height),
        "left" => (node.x, node.y + node.height / 2.0),
        _ => (node.x + node.width, node.y + node.height / 2.0),
    }
}

/// Render a JSON Canvas file into a theme-matched standalone SVG string.
pub fn render_canvas_svg(
    canvas: &CanvasFile,
    bg: &str,
    card_bg: &str,
    border: &str,
    text: &str,
    accent: &str,
    muted: &str,
) -> String {
    let (ox, oy, width, height) = canvas.bounds();
    let mut svg = String::new();
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width:.1} {height:.1}" width="{width:.0}" height="{height:.0}" font-family="sans-serif">"#
    );
    let _ = writeln!(
        svg,
        r#"<defs><marker id="c-arr" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto"><path d="M 0 1 L 10 5 L 0 9 z" fill="{accent}"/></marker></defs>"#
    );
    let _ = writeln!(
        svg,
        r#"<rect x="0" y="0" width="{width:.1}" height="{height:.1}" rx="8" fill="{bg}"/>"#
    );

    let node_map: HashMap<&str, &CanvasNode> =
        canvas.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    // Draw group nodes first (background layer).
    for n in canvas.nodes.iter().filter(|n| n.kind == "group") {
        let x = n.x - ox;
        let y = n.y - oy;
        let _ = writeln!(
            svg,
            r#"<rect x="{x:.1}" y="{y:.1}" width="{:.1}" height="{:.1}" rx="8" fill="{card_bg}" fill-opacity="0.35" stroke="{muted}" stroke-dasharray="6,4" stroke-width="1.2"/>"#,
            n.width, n.height
        );
        if let Some(lbl) = &n.label {
            let _ = writeln!(
                svg,
                r#"<text x="{:.1}" y="{:.1}" fill="{muted}" font-size="11" font-weight="bold">{}</text>"#,
                x + 12.0,
                y + 18.0,
                escape_xml(lbl)
            );
        }
    }

    // Draw edges.
    for e in &canvas.edges {
        if let (Some(&src), Some(&dst)) = (
            node_map.get(e.from_node.as_str()),
            node_map.get(e.to_node.as_str()),
        ) {
            let (x1, y1) = anchor_point(src, e.from_side.as_deref());
            let (x2, y2) = anchor_point(dst, e.to_side.as_deref());
            let (sx, sy, ex, ey) = (x1 - ox, y1 - oy, x2 - ox, y2 - oy);
            let _ = writeln!(
                svg,
                r#"<line x1="{sx:.1}" y1="{sy:.1}" x2="{ex:.1}" y2="{ey:.1}" stroke="{accent}" stroke-width="1.8" marker-end="url(#c-arr)"/>"#
            );
            if let Some(lbl) = &e.label {
                let _ = writeln!(
                    svg,
                    r#"<text x="{:.1}" y="{:.1}" fill="{text}" font-size="11" text-anchor="middle">{}</text>"#,
                    (sx + ex) / 2.0,
                    (sy + ey) / 2.0 - 6.0,
                    escape_xml(lbl)
                );
            }
        }
    }

    // Draw content nodes (text, file, link).
    for n in canvas.nodes.iter().filter(|n| n.kind != "group") {
        let x = n.x - ox;
        let y = n.y - oy;
        let _ = writeln!(
            svg,
            r#"<rect x="{x:.1}" y="{y:.1}" width="{:.1}" height="{:.1}" rx="6" fill="{card_bg}" stroke="{border}" stroke-width="1.5"/>"#,
            n.width, n.height
        );
        let content = match n.kind.as_str() {
            "file" => n.file.as_deref().unwrap_or("note.md"),
            "link" => n.url.as_deref().unwrap_or("https://"),
            _ => n.text.as_deref().unwrap_or(""),
        };
        for (li, line) in content.lines().take(8).enumerate() {
            let clipped: String = line.chars().take(48).collect();
            let _ = writeln!(
                svg,
                r#"<text x="{:.1}" y="{:.1}" fill="{text}" font-size="12">{}</text>"#,
                x + 12.0,
                y + 22.0 + li as f32 * 16.0,
                escape_xml(&clipped)
            );
        }
    }

    svg.push_str("</svg>");
    svg
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_obsidian_canvas_and_renders_svg() {
        let raw = r#"{
            "nodes": [
                { "id": "n1", "type": "text", "x": 0, "y": 0, "width": 200, "height": 100, "text": "Hello Canvas", "custom": 1 },
                { "id": "n2", "type": "file", "x": 300, "y": 20, "width": 180, "height": 80, "file": "notes/a.md" }
            ],
            "edges": [
                { "id": "e1", "fromNode": "n1", "fromSide": "right", "toNode": "n2", "toSide": "left", "label": "links" }
            ]
        }"#;
        let canvas = CanvasFile::from_json(raw).unwrap();
        assert_eq!(canvas.nodes.len(), 2);
        assert_eq!(canvas.edges.len(), 1);
        let reencoded = canvas.to_json().unwrap();
        assert!(reencoded.contains("\"custom\": 1"));
        let svg = render_canvas_svg(&canvas, "#141417", "#1e1e22", "#8b5cf6", "#e8e8ee", "#a78bfa", "#8e8e9e");
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("Hello Canvas"));
        assert!(svg.ends_with("</svg>"));
        // Verify full round-trip preserves all Obsidian JSON Canvas fields.
        let reparsed = CanvasFile::from_json(&reencoded).unwrap();
        assert_eq!(reparsed, canvas);
    }
}
