use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::index::Index;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GraphNode {
    pub id: String,
    pub title: String,
    pub x: f32,
    pub y: f32,
    pub degree: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GraphSnapshot {
    pub width: f32,
    pub height: f32,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

impl Index {
    /// Build a force-directed graph snapshot of the vault (or a local neighborhood around `center`).
    pub fn graph_snapshot(
        &self,
        center: Option<&str>,
        depth: usize,
        include_orphans: bool,
    ) -> Result<GraphSnapshot> {
        let all_notes = self.list_notes()?;
        let mut titles: HashMap<String, String> = HashMap::new();
        let mut adj: HashMap<String, HashSet<String>> = HashMap::new();
        let mut raw_edges: Vec<(String, String)> = Vec::new();
        let mut seen_edges: HashSet<(String, String)> = HashSet::new();

        for n in &all_notes {
            titles.insert(n.path.clone(), n.title.clone());
            adj.entry(n.path.clone()).or_default();
        }
        for n in &all_notes {
            if let Some(links) = self.get_links(&n.path)? {
                for out in links.outgoing {
                    if let Some(target) = out.target_path {
                        if target != n.path && titles.contains_key(&target) {
                            let key = (n.path.clone(), target.clone());
                            if seen_edges.insert(key.clone()) {
                                raw_edges.push(key);
                            }
                            adj.entry(n.path.clone()).or_default().insert(target.clone());
                            adj.entry(target).or_default().insert(n.path.clone());
                        }
                    }
                }
            }
        }

        // Filter to local neighborhood if requested.
        let allowed: HashSet<String> = if let Some(c) = center {
            if titles.contains_key(c) {
                let mut vis = HashSet::new();
                let mut q = VecDeque::new();
                vis.insert(c.to_string());
                q.push_back((c.to_string(), 0usize));
                while let Some((cur, d)) = q.pop_front() {
                    if d >= depth {
                        continue;
                    }
                    if let Some(neighbors) = adj.get(&cur) {
                        for nb in neighbors {
                            if vis.insert(nb.clone()) {
                                q.push_back((nb.clone(), d + 1));
                            }
                        }
                    }
                }
                vis
            } else {
                HashSet::new()
            }
        } else {
            all_notes
                .iter()
                .filter(|n| {
                    include_orphans || adj.get(&n.path).is_some_and(|s| !s.is_empty())
                })
                .map(|n| n.path.clone())
                .collect()
        };

        let mut node_ids: Vec<String> = allowed.into_iter().collect();
        node_ids.sort();
        let edges: Vec<GraphEdge> = raw_edges
            .into_iter()
            .filter(|(s, t)| {
                node_ids.binary_search(s).is_ok() && node_ids.binary_search(t).is_ok()
            })
            .map(|(source, target)| GraphEdge { source, target })
            .collect();

        let width = 820.0_f32;
        let height = 540.0_f32;
        let mut nodes = layout_force_directed(&node_ids, &titles, &adj, &edges, width, height);
        nodes.sort_by(|a, b| a.id.cmp(&b.id));

        Ok(GraphSnapshot {
            width,
            height,
            nodes,
            edges,
        })
    }
}

fn layout_force_directed(
    node_ids: &[String],
    titles: &HashMap<String, String>,
    adj: &HashMap<String, HashSet<String>>,
    edges: &[GraphEdge],
    width: f32,
    height: f32,
) -> Vec<GraphNode> {
    let n = node_ids.len();
    if n == 0 {
        return Vec::new();
    }
    let idx_of: HashMap<&str, usize> = node_ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();

    let cx = width / 2.0;
    let cy = height / 2.0;
    let init_r = (width.min(height) * 0.34).max(80.0);

    // Deterministic circular initial placement.
    let mut pos: Vec<(f32, f32)> = (0..n)
        .map(|i| {
            let angle = (i as f32 / n as f32) * std::f32::consts::TAU;
            (cx + init_r * angle.cos(), cy + init_r * angle.sin())
        })
        .collect();

    if n > 1 {
        let area = width * height;
        let k = (area / n as f32).sqrt() * 0.72;
        let mut disp = vec![(0.0_f32, 0.0_f32); n];
        let iterations = 60;

        for iter in 0..iterations {
            for d in &mut disp {
                *d = (0.0, 0.0);
            }
            // Repulsive forces
            for i in 0..n {
                for j in (i + 1)..n {
                    let dx = pos[i].0 - pos[j].0;
                    let dy = pos[i].1 - pos[j].1;
                    let dist = (dx * dx + dy * dy).sqrt().max(1.0);
                    let f = (k * k) / dist;
                    let fx = (dx / dist) * f;
                    let fy = (dy / dist) * f;
                    disp[i].0 += fx;
                    disp[i].1 += fy;
                    disp[j].0 -= fx;
                    disp[j].1 -= fy;
                }
            }
            // Attractive spring forces along edges
            for e in edges {
                if let (Some(&i), Some(&j)) = (idx_of.get(e.source.as_str()), idx_of.get(e.target.as_str())) {
                    let dx = pos[i].0 - pos[j].0;
                    let dy = pos[i].1 - pos[j].1;
                    let dist = (dx * dx + dy * dy).sqrt().max(1.0);
                    let f = (dist * dist) / k;
                    let fx = (dx / dist) * f;
                    let fy = (dy / dist) * f;
                    disp[i].0 -= fx;
                    disp[i].1 -= fy;
                    disp[j].0 += fx;
                    disp[j].1 += fy;
                }
            }
            // Gentle centering gravity
            for i in 0..n {
                disp[i].0 += (cx - pos[i].0) * 0.05;
                disp[i].1 += (cy - pos[i].1) * 0.05;
            }
            // Cool temperature step
            let temp = (1.0 - iter as f32 / iterations as f32) * 32.0 + 2.0;
            for i in 0..n {
                let dlen = (disp[i].0 * disp[i].0 + disp[i].1 * disp[i].1).sqrt().max(1e-4);
                let step = dlen.min(temp);
                pos[i].0 = (pos[i].0 + (disp[i].0 / dlen) * step).clamp(56.0, width - 56.0);
                pos[i].1 = (pos[i].1 + (disp[i].1 / dlen) * step).clamp(44.0, height - 44.0);
            }
        }
    }

    node_ids
        .iter()
        .enumerate()
        .map(|(i, id)| GraphNode {
            id: id.clone(),
            title: titles.get(id).cloned().unwrap_or_else(|| id.clone()),
            x: pos[i].0,
            y: pos[i].1,
            degree: adj.get(id).map_or(0, HashSet::len),
        })
        .collect()
}

/// Render a `GraphSnapshot` as a crisp, theme-matched standalone SVG string.
pub fn render_graph_svg(
    snap: &GraphSnapshot,
    bg: &str,
    node_color: &str,
    active_color: &str,
    edge_color: &str,
    text_color: &str,
    active_path: Option<&str>,
) -> String {
    let mut svg = String::new();
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {:.1} {:.1}" width="{:.0}" height="{:.0}" font-family="sans-serif">"#,
        snap.width, snap.height, snap.width, snap.height
    );
    let _ = writeln!(
        svg,
        r#"<rect x="0" y="0" width="{:.1}" height="{:.1}" rx="8" fill="{bg}"/>"#,
        snap.width, snap.height
    );

    let pos_map: HashMap<&str, (f32, f32)> = snap
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), (n.x, n.y)))
        .collect();

    for e in &snap.edges {
        if let (Some(&(x1, y1)), Some(&(x2, y2))) =
            (pos_map.get(e.source.as_str()), pos_map.get(e.target.as_str()))
        {
            let _ = writeln!(
                svg,
                r#"<line x1="{x1:.1}" y1="{y1:.1}" x2="{x2:.1}" y2="{y2:.1}" stroke="{edge_color}" stroke-width="1.3" stroke-opacity="0.65"/>"#
            );
        }
    }

    for n in &snap.nodes {
        let is_active = active_path.is_some_and(|p| p == n.id);
        let r = (6.0 + (n.degree as f32).min(8.0) * 1.4).min(17.0);
        let fill = if is_active { active_color } else { node_color };
        let _ = writeln!(
            svg,
            r#"<circle cx="{:.1}" cy="{:.1}" r="{r:.1}" fill="{fill}" stroke="{bg}" stroke-width="2"/>"#,
            n.x, n.y
        );
        let label = escape_xml(&n.title);
        let _ = writeln!(
            svg,
            r#"<text x="{:.1}" y="{:.1}" fill="{text_color}" font-size="11" text-anchor="middle">{label}</text>"#,
            n.x,
            n.y + r + 13.0
        );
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
    use crate::vault::Vault;
    use tempfile::tempdir;

    #[test]
    fn builds_global_and_local_graph_snapshot() {
        let dir = tempdir().unwrap();
        let vault = Vault::init(dir.path()).unwrap();
        vault.write_note("a.md", "# Alpha\nSee [[b]].\n").unwrap();
        vault.write_note("b.md", "# Beta\nSee [[c]].\n").unwrap();
        vault.write_note("c.md", "# Gamma\nLeaf.\n").unwrap();
        vault.write_note("orphan.md", "# Orphan\nAlone.\n").unwrap();

        let index = Index::open_and_sync(&vault).unwrap();
        let global = index.graph_snapshot(None, 2, false).unwrap();
        assert_eq!(global.nodes.len(), 3);
        assert_eq!(global.edges.len(), 2);

        let local = index.graph_snapshot(Some("a.md"), 1, false).unwrap();
        assert_eq!(local.nodes.len(), 2);

        let svg = render_graph_svg(&global, "#141417", "#8b5cf6", "#34d399", "#6b7280", "#e8e8ee", Some("a.md"));
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("Alpha"));
        assert!(svg.ends_with("</svg>"));
    }
}
