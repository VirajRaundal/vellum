use crate::backend::PdfBackend;
use crate::model::{
    NormRect, OutlineEntry, PageOrigin, RawHorizontalRule, RawImageObj, RawPage, RawPathObj,
    RawTextSpan,
};
use anyhow::{Context, Result};
use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Pure-Rust PDF text & layout extractor backed by `lopdf`.
pub struct LopdfBackend {
    pdf_path: PathBuf,
    doc: Document,
    page_ids: Vec<ObjectId>,
    decryption_failed: bool,
}

impl LopdfBackend {
    pub fn open(pdf_path: &Path) -> Result<Self> {
        let mut doc = Document::load(pdf_path)
            .with_context(|| format!("lopdf failed opening {}", pdf_path.display()))?;
        let mut decryption_failed = false;
        if doc.is_encrypted() {
            if let Err(err) = doc.decrypt("") {
                eprintln!(
                    "[vellum] lopdf empty-password decrypt skipped for {}: {err}",
                    pdf_path.display()
                );
                decryption_failed = true;
            }
        }
        let pages_map = doc.get_pages();
        let mut ordered: Vec<(u32, ObjectId)> = pages_map.into_iter().collect();
        ordered.sort_by_key(|(num, _)| *num);
        let page_ids: Vec<ObjectId> = ordered.into_iter().map(|(_, id)| id).collect();
        Ok(Self {
            pdf_path: pdf_path.to_path_buf(),
            doc,
            page_ids,
            decryption_failed,
        })
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn pdf_path(&self) -> &Path {
        &self.pdf_path
    }

    pub fn decryption_failed(&self) -> bool {
        self.decryption_failed
    }

    pub fn extract_title_and_author(&self, fallback_title: &str) -> (String, Option<String>) {
        let fallback = clean_human_title(fallback_title);
        if self.decryption_failed {
            return (fallback, None);
        }

        let mut title = None;
        let mut author = None;

        if let Ok(info_obj) = self.doc.trailer.get(b"Info") {
            if let Some(info_dict) = resolve_dict(&self.doc, info_obj) {
                if let Ok(t_obj) = info_dict.get(b"Title") {
                    if let Some(s) = decode_pdf_text_string(&self.doc, t_obj)
                        .and_then(|raw| sanitize_metadata_text(&raw, true))
                    {
                        title = Some(clean_human_title(&s));
                    }
                }
                if let Ok(a_obj) = info_dict.get(b"Author") {
                    if let Some(s) = decode_pdf_text_string(&self.doc, a_obj)
                        .and_then(|raw| sanitize_metadata_text(&raw, false))
                    {
                        author = Some(s);
                    }
                }
            }
        }

        (title.unwrap_or(fallback), author)
    }
}

impl PdfBackend for LopdfBackend {
    fn page_count(&self) -> Result<u32> {
        Ok(self.page_ids.len() as u32)
    }

    fn extract_outline(&self) -> Result<Vec<OutlineEntry>> {
        if self.decryption_failed {
            return Ok(Vec::new());
        }
        extract_outline_from_doc(&self.doc, &self.page_ids)
    }

    fn extract_page_geometry(&self, page_index: u32) -> Result<RawPage> {
        let page_id = *self
            .page_ids
            .get(page_index as usize)
            .with_context(|| format!("Page index {page_index} out of bounds"))?;
        if self.decryption_failed {
            let (_, _, box_w, box_h) = read_page_box(&self.doc, page_id);
            return Ok(RawPage {
                page_index,
                width_pt: box_w.abs().max(1.0),
                height_pt: box_h.abs().max(1.0),
                spans: Vec::new(),
                horizontal_rules: Vec::new(),
                images: Vec::new(),
                paths: Vec::new(),
                max_image_coverage: 0.0,
                origin: PageOrigin::DigitalPdf,
            });
        }
        extract_raw_page_from_doc(&self.doc, page_index, page_id)
    }
}

// ---------------------------------------------------------------------------
// Outline & Metadata Extraction
// ---------------------------------------------------------------------------

fn extract_outline_from_doc(doc: &Document, page_ids: &[ObjectId]) -> Result<Vec<OutlineEntry>> {
    let mut page_lookup: HashMap<ObjectId, u32> = HashMap::with_capacity(page_ids.len());
    for (idx, id) in page_ids.iter().enumerate() {
        page_lookup.insert(*id, idx as u32);
    }

    let Ok(catalog) = doc.catalog() else {
        return Ok(Vec::new());
    };
    let Ok(outlines_ref) = catalog.get(b"Outlines") else {
        return Ok(Vec::new());
    };
    let Some(outlines_dict) = resolve_dict(doc, outlines_ref) else {
        return Ok(Vec::new());
    };
    let Ok(first_ref) = outlines_dict.get(b"First") else {
        return Ok(Vec::new());
    };
    let named_dests = collect_named_dests(doc, catalog);

    let mut entries = Vec::new();
    let mut visited = HashSet::new();
    walk_outline_siblings(
        doc,
        first_ref,
        1,
        &page_lookup,
        &named_dests,
        &mut visited,
        &mut entries,
    );
    Ok(entries)
}

fn walk_outline_siblings(
    doc: &Document,
    first_obj: &Object,
    level: u8,
    page_lookup: &HashMap<ObjectId, u32>,
    named_dests: &HashMap<Vec<u8>, Object>,
    visited: &mut HashSet<ObjectId>,
    out: &mut Vec<OutlineEntry>,
) {
    let mut current_id = first_obj.as_reference().ok();
    while let Some(obj_id) = current_id {
        if !visited.insert(obj_id) {
            break;
        }
        let Ok(dict) = doc.get_dictionary(obj_id) else {
            break;
        };

        if let Ok(title_obj) = dict.get(b"Title") {
            if let Some(title) = decode_pdf_text_string(doc, title_obj)
                .and_then(|raw| sanitize_metadata_text(&raw, false))
            {
                if let Some((page_idx, y_norm)) =
                    resolve_outline_dest(doc, dict, page_lookup, named_dests)
                {
                    out.push(OutlineEntry {
                        title,
                        level,
                        page_index: page_idx,
                        dest_y_norm: y_norm,
                    });
                }
            }
        }

        if let Ok(child_first) = dict.get(b"First") {
            walk_outline_siblings(
                doc,
                child_first,
                level.saturating_add(1),
                page_lookup,
                named_dests,
                visited,
                out,
            );
        }

        current_id = dict.get(b"Next").ok().and_then(|o| o.as_reference().ok());
    }
}

fn collect_named_dests(doc: &Document, catalog: &Dictionary) -> HashMap<Vec<u8>, Object> {
    let mut map = HashMap::new();
    if let Ok(dests_obj) = catalog.get(b"Dests") {
        if let Some(dests_dict) = resolve_dict(doc, dests_obj) {
            for (k, v) in dests_dict.iter() {
                map.insert(k.clone(), v.clone());
            }
        }
    }
    if let Ok(names_obj) = catalog.get(b"Names") {
        if let Some(names_dict) = resolve_dict(doc, names_obj) {
            if let Ok(dests_tree) = names_dict.get(b"Dests") {
                let mut seen = HashSet::new();
                collect_name_tree(doc, dests_tree, &mut seen, &mut map);
            }
        }
    }
    map
}

fn collect_name_tree(
    doc: &Document,
    node_obj: &Object,
    seen: &mut HashSet<ObjectId>,
    out: &mut HashMap<Vec<u8>, Object>,
) {
    if let Ok(id) = node_obj.as_reference() {
        if !seen.insert(id) {
            return;
        }
    }
    let Some(dict) = resolve_dict(doc, node_obj) else {
        return;
    };
    if let Ok(names_obj) = dict.get(b"Names") {
        if let Some(arr) = resolve_array(doc, names_obj) {
            for pair in arr.as_chunks::<2>().0 {
                if let Ok(bytes) = resolve_bytes(doc, &pair[0]) {
                    out.insert(bytes, pair[1].clone());
                }
            }
        }
    }
    if let Ok(kids_obj) = dict.get(b"Kids") {
        if let Some(kids) = resolve_array(doc, kids_obj) {
            for kid in kids {
                collect_name_tree(doc, kid, seen, out);
            }
        }
    }
}

fn resolve_outline_dest(
    doc: &Document,
    item_dict: &Dictionary,
    page_lookup: &HashMap<ObjectId, u32>,
    named_dests: &HashMap<Vec<u8>, Object>,
) -> Option<(u32, Option<f32>)> {
    let dest_obj = if let Ok(d) = item_dict.get(b"Dest") {
        d.clone()
    } else if let Ok(a) = item_dict.get(b"A") {
        let act = resolve_dict(doc, a)?;
        let s_name = act.get(b"S").ok().and_then(|o| o.as_name().ok())?;
        if s_name != b"GoTo" {
            return None;
        }
        act.get(b"D").ok()?.clone()
    } else {
        return None;
    };

    resolve_dest_object(doc, &dest_obj, page_lookup, named_dests)
}

fn resolve_dest_object(
    doc: &Document,
    dest_obj: &Object,
    page_lookup: &HashMap<ObjectId, u32>,
    named_dests: &HashMap<Vec<u8>, Object>,
) -> Option<(u32, Option<f32>)> {
    if let Ok(arr) = dest_obj.as_array() {
        return parse_dest_array(doc, arr, page_lookup);
    }
    if let Ok(ref_id) = dest_obj.as_reference() {
        if let Ok(resolved) = doc.get_object(ref_id) {
            if let Ok(arr) = resolved.as_array() {
                return parse_dest_array(doc, arr, page_lookup);
            }
            if let Ok(dict) = resolved.as_dict() {
                if let Ok(inner_d) = dict.get(b"D") {
                    if let Some(arr) = resolve_array(doc, inner_d) {
                        return parse_dest_array(doc, arr, page_lookup);
                    }
                }
            }
        }
    }
    if let Ok(name_bytes) = resolve_bytes(doc, dest_obj) {
        if let Some(mapped) = named_dests.get(&name_bytes) {
            if let Some(arr) = resolve_array(doc, mapped) {
                return parse_dest_array(doc, arr, page_lookup);
            }
            if let Some(dict) = resolve_dict(doc, mapped) {
                if let Ok(inner_d) = dict.get(b"D") {
                    if let Some(arr) = resolve_array(doc, inner_d) {
                        return parse_dest_array(doc, arr, page_lookup);
                    }
                }
            }
        }
    }
    None
}

fn parse_dest_array(
    doc: &Document,
    arr: &[Object],
    page_lookup: &HashMap<ObjectId, u32>,
) -> Option<(u32, Option<f32>)> {
    let page_ref = arr.first()?.as_reference().ok()?;
    let &page_idx = page_lookup.get(&page_ref)?;
    // Estimate dest_y_norm if /XYZ [left top zoom] or /FitH [top]
    let y_norm = if arr.len() >= 4 {
        if let Ok(kind) = arr[1].as_name() {
            if kind == b"XYZ" {
                object_as_f32(&arr[3]).and_then(|top_pt| {
                    let (_, by0, _, bh) = read_page_box(doc, page_ref);
                    if bh > 1.0 {
                        Some((1.0 - (top_pt - by0) / bh).clamp(0.0, 1.0))
                    } else {
                        None
                    }
                })
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };
    Some((page_idx, y_norm))
}

// ---------------------------------------------------------------------------
// Page Content Stream & Geometry Extractor
// ---------------------------------------------------------------------------

pub fn extract_raw_page_from_doc(
    doc: &Document,
    page_index: u32,
    page_id: ObjectId,
) -> Result<RawPage> {
    let (box_x0, box_y0, box_w, box_h) = read_page_box(doc, page_id);
    let page_width_pt = box_w.abs().max(1.0);
    let page_height_pt = box_h.abs().max(1.0);

    let resources = collect_inherited_resources(doc, page_id);
    let content_bytes = doc.get_page_content(page_id).unwrap_or_default();

    let mut extractor = PageContentExtractor {
        doc,
        box_x0,
        box_y0,
        page_width_pt,
        page_height_pt,
        spans: Vec::new(),
        horizontal_rules: Vec::new(),
        images: Vec::new(),
        paths: Vec::new(),
        max_image_coverage: 0.0,
        font_cache: HashMap::new(),
    };

    extractor.interpret_stream(&content_bytes, &resources, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 0);

    Ok(RawPage {
        page_index,
        width_pt: page_width_pt,
        height_pt: page_height_pt,
        spans: extractor.spans,
        horizontal_rules: extractor.horizontal_rules,
        images: extractor.images,
        paths: extractor.paths,
        max_image_coverage: extractor.max_image_coverage,
        origin: PageOrigin::DigitalPdf,
    })
}

struct PageResources {
    fonts: HashMap<Vec<u8>, ObjectIdOrDict>,
    xobjects: HashMap<Vec<u8>, ObjectId>,
}

#[derive(Clone)]
enum ObjectIdOrDict {
    Id(ObjectId),
    Inline(Dictionary),
}

fn collect_inherited_resources(doc: &Document, node_id: ObjectId) -> PageResources {
    let mut chain = Vec::new();
    let mut cur = Some(node_id);
    let mut guard = 0;
    while let Some(id) = cur {
        if guard > 32 {
            break;
        }
        guard += 1;
        chain.push(id);
        cur = doc
            .get_dictionary(id)
            .ok()
            .and_then(|d| d.get(b"Parent").ok())
            .and_then(|p| p.as_reference().ok());
    }
    chain.reverse();

    let mut res = PageResources {
        fonts: HashMap::new(),
        xobjects: HashMap::new(),
    };
    for id in chain {
        if let Ok(dict) = doc.get_dictionary(id) {
            merge_resources_dict(doc, dict, &mut res);
        }
    }
    res
}

fn merge_resources_dict(doc: &Document, owner_dict: &Dictionary, res: &mut PageResources) {
    let Ok(res_obj) = owner_dict.get(b"Resources") else {
        return;
    };
    let Some(res_dict) = resolve_dict(doc, res_obj) else {
        return;
    };

    if let Ok(font_obj) = res_dict.get(b"Font") {
        if let Some(font_dict) = resolve_dict(doc, font_obj) {
            for (name, val) in font_dict.iter() {
                if let Ok(id) = val.as_reference() {
                    res.fonts.insert(name.clone(), ObjectIdOrDict::Id(id));
                } else if let Ok(inline) = val.as_dict() {
                    res.fonts
                        .insert(name.clone(), ObjectIdOrDict::Inline(inline.clone()));
                }
            }
        }
    }

    if let Ok(xo_obj) = res_dict.get(b"XObject") {
        if let Some(xo_dict) = resolve_dict(doc, xo_obj) {
            for (name, val) in xo_dict.iter() {
                if let Ok(id) = val.as_reference() {
                    res.xobjects.insert(name.clone(), id);
                }
            }
        }
    }
}

#[derive(Clone)]
struct GraphicsState {
    ctm: [f32; 6],
    tm: [f32; 6],
    tlm: [f32; 6],
    font_key: Option<Vec<u8>>,
    font_size: f32,
    tc: f32,
    tw: f32,
    th: f32,
    tl: f32,
    tr: i32,
    ts: f32,
}

impl Default for GraphicsState {
    fn default() -> Self {
        Self {
            ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            tm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            tlm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            font_key: None,
            font_size: 12.0,
            tc: 0.0,
            tw: 0.0,
            th: 1.0,
            tl: 0.0,
            tr: 0,
            ts: 0.0,
        }
    }
}

#[derive(Default)]
struct PathAccumulator {
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    has_point: bool,
    segment_count: u32,
}

impl PathAccumulator {
    fn add_point(&mut self, x: f32, y: f32) {
        if !self.has_point {
            self.min_x = x;
            self.max_x = x;
            self.min_y = y;
            self.max_y = y;
            self.has_point = true;
        } else {
            self.min_x = self.min_x.min(x);
            self.max_x = self.max_x.max(x);
            self.min_y = self.min_y.min(y);
            self.max_y = self.max_y.max(y);
        }
    }

    fn clear(&mut self) {
        self.has_point = false;
        self.segment_count = 0;
    }
}

struct PageContentExtractor<'a> {
    doc: &'a Document,
    box_x0: f32,
    box_y0: f32,
    page_width_pt: f32,
    page_height_pt: f32,
    spans: Vec<RawTextSpan>,
    horizontal_rules: Vec<RawHorizontalRule>,
    images: Vec<RawImageObj>,
    paths: Vec<RawPathObj>,
    max_image_coverage: f32,
    font_cache: HashMap<ObjectId, PdfFontInfo>,
}

impl<'a> PageContentExtractor<'a> {
    fn interpret_stream(
        &mut self,
        stream_bytes: &[u8],
        resources: &PageResources,
        initial_ctm: [f32; 6],
        depth: u8,
    ) {
        if depth > 8 || stream_bytes.is_empty() {
            return;
        }
        let Ok(content) = Content::decode(stream_bytes) else {
            return;
        };

        let mut gs = GraphicsState {
            ctm: initial_ctm,
            ..Default::default()
        };
        let mut stack: Vec<GraphicsState> = Vec::new();
        let mut in_text = false;
        let mut path_acc = PathAccumulator::default();

        for op in &content.operations {
            self.execute_operation(
                op,
                &mut gs,
                &mut stack,
                &mut in_text,
                &mut path_acc,
                resources,
                depth,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_operation(
        &mut self,
        op: &lopdf::content::Operation,
        gs: &mut GraphicsState,
        stack: &mut Vec<GraphicsState>,
        in_text: &mut bool,
        path_acc: &mut PathAccumulator,
        resources: &PageResources,
        depth: u8,
    ) {
        let ops = &op.operands;
        match op.operator.as_str() {
            "q" => stack.push(gs.clone()),
            "Q" => {
                if let Some(prev) = stack.pop() {
                    *gs = prev;
                }
            }
            "cm" if ops.len() >= 6 => {
                if let Some(m) = read_matrix(ops) {
                    gs.ctm = mul_matrix(m, gs.ctm);
                }
            }
            "BT" => {
                *in_text = true;
                gs.tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                gs.tlm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
            }
            "ET" => *in_text = false,
            "m" | "l" | "c" | "re" => Self::accumulate_path_op(&op.operator, ops, gs.ctm, path_acc),
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                let is_stroked = matches!(op.operator.as_str(), "S" | "s" | "B" | "B*" | "b" | "b*");
                let is_filled = !matches!(op.operator.as_str(), "S" | "s");
                self.flush_path(path_acc, is_stroked, is_filled);
            }
            "n" | "W" | "W*" => path_acc.clear(),
            "Do" if !ops.is_empty() => {
                if let Ok(name) = ops[0].as_name() {
                    if let Some(&xo_id) = resources.xobjects.get(name) {
                        self.handle_xobject(xo_id, resources, &gs.ctm, depth);
                    }
                }
            }
            op_name => self.execute_text_op(op_name, ops, gs, *in_text, resources),
        }
    }

    fn execute_text_op(
        &mut self,
        op_name: &str,
        ops: &[Object],
        gs: &mut GraphicsState,
        in_text: bool,
        resources: &PageResources,
    ) {
        match op_name {
            "Tf" if ops.len() >= 2 => {
                if let Ok(name) = ops[0].as_name() {
                    gs.font_key = Some(name.to_vec());
                }
                if let Some(sz) = object_as_f32(&ops[1]) {
                    gs.font_size = sz;
                }
            }
            "Tm" if ops.len() >= 6 => {
                if let Some(m) = read_matrix(ops) {
                    gs.tm = m;
                    gs.tlm = m;
                }
            }
            "Td" if ops.len() >= 2 => Self::apply_text_offset(gs, ops, false),
            "TD" if ops.len() >= 2 => Self::apply_text_offset(gs, ops, true),
            "T*" => {
                gs.tlm = mul_matrix([1.0, 0.0, 0.0, 1.0, 0.0, -gs.tl], gs.tlm);
                gs.tm = gs.tlm;
            }
            "TL" if !ops.is_empty() => gs.tl = object_as_f32(&ops[0]).unwrap_or(gs.tl),
            "Tc" if !ops.is_empty() => gs.tc = object_as_f32(&ops[0]).unwrap_or(gs.tc),
            "Tw" if !ops.is_empty() => gs.tw = object_as_f32(&ops[0]).unwrap_or(gs.tw),
            "Tz" if !ops.is_empty() => gs.th = object_as_f32(&ops[0]).unwrap_or(100.0) / 100.0,
            "Tr" if !ops.is_empty() => gs.tr = object_as_f32(&ops[0]).unwrap_or(0.0) as i32,
            "Ts" if !ops.is_empty() => gs.ts = object_as_f32(&ops[0]).unwrap_or(0.0),
            "Tj" if in_text && !ops.is_empty() => {
                if let Ok(bytes) = ops[0].as_str() {
                    self.emit_text_bytes(gs, resources, bytes);
                }
            }
            "'" if in_text && !ops.is_empty() => {
                gs.tlm = mul_matrix([1.0, 0.0, 0.0, 1.0, 0.0, -gs.tl], gs.tlm);
                gs.tm = gs.tlm;
                if let Ok(bytes) = ops[0].as_str() {
                    self.emit_text_bytes(gs, resources, bytes);
                }
            }
            "\"" if in_text && ops.len() >= 3 => {
                gs.tw = object_as_f32(&ops[0]).unwrap_or(gs.tw);
                gs.tc = object_as_f32(&ops[1]).unwrap_or(gs.tc);
                gs.tlm = mul_matrix([1.0, 0.0, 0.0, 1.0, 0.0, -gs.tl], gs.tlm);
                gs.tm = gs.tlm;
                if let Ok(bytes) = ops[2].as_str() {
                    self.emit_text_bytes(gs, resources, bytes);
                }
            }
            "TJ" if in_text && !ops.is_empty() => {
                if let Ok(arr) = ops[0].as_array() {
                    self.emit_tj_array(gs, resources, arr);
                }
            }
            _ => {}
        }
    }

    fn apply_text_offset(gs: &mut GraphicsState, ops: &[Object], update_leading: bool) {
        let tx = object_as_f32(&ops[0]).unwrap_or(0.0);
        let ty = object_as_f32(&ops[1]).unwrap_or(0.0);
        if update_leading {
            gs.tl = -ty;
        }
        gs.tlm = mul_matrix([1.0, 0.0, 0.0, 1.0, tx, ty], gs.tlm);
        gs.tm = gs.tlm;
    }

    fn accumulate_path_op(
        op_name: &str,
        ops: &[Object],
        ctm: [f32; 6],
        path_acc: &mut PathAccumulator,
    ) {
        match op_name {
            "m" | "l" if ops.len() >= 2 => {
                if let (Some(x), Some(y)) = (object_as_f32(&ops[0]), object_as_f32(&ops[1])) {
                    let (ux, uy) = apply_point(ctm, x, y);
                    path_acc.add_point(ux, uy);
                    if op_name == "l" {
                        path_acc.segment_count += 1;
                    }
                }
            }
            "c" if ops.len() >= 6 => {
                for pair in [(0, 1), (2, 3), (4, 5)] {
                    if let (Some(x), Some(y)) =
                        (object_as_f32(&ops[pair.0]), object_as_f32(&ops[pair.1]))
                    {
                        let (ux, uy) = apply_point(ctm, x, y);
                        path_acc.add_point(ux, uy);
                    }
                }
                path_acc.segment_count += 1;
            }
            "re" if ops.len() >= 4 => {
                if let (Some(x), Some(y), Some(w), Some(h)) = (
                    object_as_f32(&ops[0]),
                    object_as_f32(&ops[1]),
                    object_as_f32(&ops[2]),
                    object_as_f32(&ops[3]),
                ) {
                    for (px, py) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
                        let (ux, uy) = apply_point(ctm, px, py);
                        path_acc.add_point(ux, uy);
                    }
                    path_acc.segment_count += 4;
                }
            }
            _ => {}
        }
    }

    fn handle_xobject(
        &mut self,
        xo_id: ObjectId,
        parent_resources: &PageResources,
        ctm: &[f32; 6],
        depth: u8,
    ) {
        let Ok(stream) = self.doc.get_object(xo_id).and_then(|o| o.as_stream()) else {
            return;
        };
        let subtype = stream
            .dict
            .get(b"Subtype")
            .ok()
            .and_then(|o| o.as_name().ok());
        match subtype {
            Some(b"Image") => {
                let pw = stream
                    .dict
                    .get(b"Width")
                    .ok()
                    .and_then(object_as_f32)
                    .unwrap_or(0.0) as u32;
                let ph = stream
                    .dict
                    .get(b"Height")
                    .ok()
                    .and_then(object_as_f32)
                    .unwrap_or(0.0) as u32;
                if pw <= 2 || ph <= 2 {
                    return;
                }
                let is_mask = stream
                    .dict
                    .get(b"ImageMask")
                    .ok()
                    .and_then(|o| o.as_bool().ok())
                    .unwrap_or(false);
                if is_mask {
                    return;
                }
                let rect = self.rect_from_unit_square(*ctm);
                let area = rect.area();
                // Ignore negligible hairline strips
                if area < 0.0005 {
                    return;
                }
                // Check if uncompressed/small decoded stream is a uniform blank tile
                if is_stream_uniform_blank(stream) {
                    return;
                }
                if area > self.max_image_coverage {
                    self.max_image_coverage = area;
                }
                self.images.push(RawImageObj {
                    rect,
                    pixel_width: pw,
                    pixel_height: ph,
                });
            }
            Some(b"Form") => {
                let mut child_res = PageResources {
                    fonts: parent_resources.fonts.clone(),
                    xobjects: parent_resources.xobjects.clone(),
                };
                merge_resources_dict(self.doc, &stream.dict, &mut child_res);
                let form_matrix = stream
                    .dict
                    .get(b"Matrix")
                    .ok()
                    .and_then(|o| resolve_array(self.doc, o))
                    .and_then(read_matrix)
                    .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                let child_ctm = mul_matrix(form_matrix, *ctm);
                let bytes = stream
                    .decompressed_content()
                    .unwrap_or_else(|_| stream.content.clone());
                self.interpret_stream(&bytes, &child_res, child_ctm, depth + 1);
            }
            _ => {}
        }
    }

    fn flush_path(&mut self, acc: &mut PathAccumulator, is_stroked: bool, is_filled: bool) {
        if !acc.has_point {
            return;
        }
        let rect = self.normalize_user_bbox(acc.min_x, acc.min_y, acc.max_x, acc.max_y);
        let w = rect.width();
        let h = rect.height();
        let is_horizontal_rule = h <= 0.006 && w >= 0.04;
        let is_vertical_rule = w <= 0.006 && h >= 0.04;
        if is_horizontal_rule {
            self.horizontal_rules.push(RawHorizontalRule {
                x0: rect.x0,
                x1: rect.x1,
                y: rect.y_center(),
            });
        }
        if w >= 0.004 || h >= 0.004 {
            self.paths.push(RawPathObj {
                rect,
                is_stroked,
                is_filled,
                is_horizontal_rule,
                is_vertical_rule,
                segment_count: acc.segment_count.max(1),
            });
        }
        acc.clear();
    }

    fn resolve_font(&mut self, resources: &PageResources, key: Option<&[u8]>) -> PdfFontInfo {
        let Some(k) = key else {
            return PdfFontInfo::default();
        };
        let Some(entry) = resources.fonts.get(k) else {
            return PdfFontInfo::default();
        };
        match entry {
            ObjectIdOrDict::Id(id) => {
                if let Some(cached) = self.font_cache.get(id) {
                    return cached.clone();
                }
                let parsed = self
                    .doc
                    .get_dictionary(*id)
                    .map(|d| parse_font_info(self.doc, d))
                    .unwrap_or_default();
                self.font_cache.insert(*id, parsed.clone());
                parsed
            }
            ObjectIdOrDict::Inline(dict) => parse_font_info(self.doc, dict),
        }
    }

    fn emit_tj_array(
        &mut self,
        gs: &mut GraphicsState,
        resources: &PageResources,
        arr: &[Object],
    ) {
        let font = self.resolve_font(resources, gs.font_key.as_deref());
        let mut run_text = String::new();
        let mut run_start_tm = gs.tm;
        let mut run_adv_t = 0.0f32;

        for item in arr {
            if let Ok(bytes) = item.as_str() {
                if run_text.is_empty() {
                    run_start_tm = gs.tm;
                    run_adv_t = 0.0;
                }
                let (decoded, adv) = decode_and_measure(&font, bytes, gs);
                run_text.push_str(&decoded);
                run_adv_t += adv;
                gs.tm[4] += adv * gs.tm[0];
                gs.tm[5] += adv * gs.tm[1];
            } else if let Some(adj) = object_as_f32(item) {
                // Positive number shifts left (tightens), negative shifts right (widens).
                let shift_t = -(adj / 1000.0) * gs.font_size.abs() * gs.th;
                // Wide positive rightward gap indicates a word boundary / column split.
                if adj <= -140.0 {
                    self.push_span(&run_text, &font, gs, run_start_tm, run_adv_t);
                    run_text.clear();
                    run_adv_t = 0.0;
                    gs.tm[4] += shift_t * gs.tm[0];
                    gs.tm[5] += shift_t * gs.tm[1];
                    run_start_tm = gs.tm;
                } else {
                    run_adv_t += shift_t;
                    gs.tm[4] += shift_t * gs.tm[0];
                    gs.tm[5] += shift_t * gs.tm[1];
                }
            }
        }

        if !run_text.is_empty() {
            self.push_span(&run_text, &font, gs, run_start_tm, run_adv_t);
        }
    }

    fn emit_text_bytes(&mut self, gs: &mut GraphicsState, resources: &PageResources, bytes: &[u8]) {
        let font = self.resolve_font(resources, gs.font_key.as_deref());
        let start_tm = gs.tm;
        let (decoded, adv_t) = decode_and_measure(&font, bytes, gs);
        gs.tm[4] += adv_t * gs.tm[0];
        gs.tm[5] += adv_t * gs.tm[1];
        self.push_span(&decoded, &font, gs, start_tm, adv_t);
    }

    fn push_span(
        &mut self,
        text: &str,
        font: &PdfFontInfo,
        gs: &GraphicsState,
        start_tm: [f32; 6],
        adv_t: f32,
    ) {
        if text.is_empty() {
            return;
        }
        let m = mul_matrix(start_tm, gs.ctm);
        let eff_size = (gs.font_size.abs() * (m[2] * m[2] + m[3] * m[3]).sqrt()).max(1.0);
        let rotation_deg = m[1].atan2(m[0]).to_degrees();

        let (x0_u, y0_u) = apply_point(m, 0.0, -eff_size_local(gs.font_size) * 0.22 + gs.ts);
        let (x1_u, y1_u) = apply_point(m, adv_t.max(0.5), eff_size_local(gs.font_size) * 0.82 + gs.ts);
        let (x2_u, y2_u) = apply_point(m, adv_t.max(0.5), -eff_size_local(gs.font_size) * 0.22 + gs.ts);
        let (x3_u, y3_u) = apply_point(m, 0.0, eff_size_local(gs.font_size) * 0.82 + gs.ts);

        let min_x = x0_u.min(x1_u).min(x2_u).min(x3_u);
        let max_x = x0_u.max(x1_u).max(x2_u).max(x3_u);
        let min_y = y0_u.min(y1_u).min(y2_u).min(y3_u);
        let max_y = y0_u.max(y1_u).max(y2_u).max(y3_u);

        let rect = self.normalize_user_bbox(min_x, min_y, max_x, max_y);
        if text.chars().all(|c| c == ' ') {
            if let Some(prev) = self.spans.last_mut() {
                let y_tol = prev.rect.height().max(rect.height()).max(0.008) * 0.65;
                if (prev.rect.y_center() - rect.y_center()).abs() <= y_tol
                    && rect.x1 >= prev.rect.x0 - 0.005
                    && !prev.text.ends_with(' ')
                {
                    prev.text.push(' ');
                }
            }
            return;
        }
        self.spans.push(RawTextSpan {
            text: text.to_string(),
            rect,
            font_size_pt: eff_size,
            font_name: font.name.clone(),
            is_bold: font.is_bold,
            is_italic: font.is_italic,
            is_monospace: font.is_monospace,
            is_invisible: gs.tr == 3,
            rotation_deg,
        });
    }

    fn normalize_user_bbox(&self, min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> NormRect {
        let nx0 = (min_x - self.box_x0) / self.page_width_pt;
        let nx1 = (max_x - self.box_x0) / self.page_width_pt;
        let ny_top = 1.0 - (max_y - self.box_y0) / self.page_height_pt;
        let ny_bot = 1.0 - (min_y - self.box_y0) / self.page_height_pt;
        NormRect::new_clamped(nx0, ny_top, nx1, ny_bot)
    }

    fn rect_from_unit_square(&self, ctm: [f32; 6]) -> NormRect {
        let pts = [
            apply_point(ctm, 0.0, 0.0),
            apply_point(ctm, 1.0, 0.0),
            apply_point(ctm, 0.0, 1.0),
            apply_point(ctm, 1.0, 1.0),
        ];
        let min_x = pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
        let max_x = pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
        let min_y = pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let max_y = pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        self.normalize_user_bbox(min_x, min_y, max_x, max_y)
    }
}

fn eff_size_local(font_size: f32) -> f32 {
    if font_size.abs() > 0.01 {
        font_size.abs()
    } else {
        1.0
    }
}

fn is_stream_uniform_blank(stream: &lopdf::Stream) -> bool {
    let raw = match stream.decompressed_content() {
        Ok(b) => b,
        Err(_) => return false,
    };
    if raw.len() < 4 || raw.len() > 2_000_000 {
        return false;
    }
    let b0 = raw[0];
    if (b0 == 0xFF || b0 == 0x00) && raw.iter().all(|&b| b == b0) {
        return true;
    }
    // Common uniform RGB white background (all >= 248)
    raw.iter().all(|&b| b >= 248)
}

// ---------------------------------------------------------------------------
// Font & Encoding Decoding (ToUnicode CMap, WinAnsi, MacRoman, Differences)
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct PdfFontInfo {
    name: String,
    is_bold: bool,
    is_italic: bool,
    is_monospace: bool,
    is_two_byte: bool,
    to_unicode: HashMap<u32, String>,
    code_table: HashMap<u8, char>,
    widths: HashMap<u32, f32>,
    default_width: f32,
}

impl Default for PdfFontInfo {
    fn default() -> Self {
        Self {
            name: String::new(),
            is_bold: false,
            is_italic: false,
            is_monospace: false,
            is_two_byte: false,
            to_unicode: HashMap::new(),
            code_table: win_ansi_map(),
            widths: HashMap::new(),
            default_width: 520.0,
        }
    }
}

fn parse_font_info(doc: &Document, dict: &Dictionary) -> PdfFontInfo {
    let base_font = dict
        .get(b"BaseFont")
        .ok()
        .and_then(|o| o.as_name().ok())
        .map(|n| String::from_utf8_lossy(n).into_owned())
        .unwrap_or_default();
    let lower = base_font.to_ascii_lowercase();
    let subtype = dict
        .get(b"Subtype")
        .ok()
        .and_then(|o| o.as_name().ok())
        .unwrap_or(b"");

    let mut is_bold = ["bold", "black", "heavy", "semibold", "demi"]
        .iter()
        .any(|k| lower.contains(k));
    let mut is_italic = ["italic", "oblique", "slant"]
        .iter()
        .any(|k| lower.contains(k));
    let mut is_monospace = ["mono", "courier", "consolas", "menlo"]
        .iter()
        .any(|k| lower.contains(k));
    let mut missing_width = 520.0f32;

    apply_font_descriptor(
        doc,
        dict,
        &mut is_bold,
        &mut is_italic,
        &mut is_monospace,
        &mut missing_width,
    );

    let (to_unicode, cmap_two_byte) = dict
        .get(b"ToUnicode")
        .ok()
        .and_then(|o| resolve_stream_bytes(doc, o))
        .map(|bytes| parse_tounicode_cmap(&bytes))
        .unwrap_or_default();

    let (code_table, is_identity) = resolve_font_encoding(doc, dict, &base_font);
    let is_two_byte = subtype == b"Type0" || is_identity || cmap_two_byte;
    let widths = resolve_font_widths(doc, dict, subtype, &mut missing_width);

    PdfFontInfo {
        name: base_font,
        is_bold,
        is_italic,
        is_monospace,
        is_two_byte,
        to_unicode,
        code_table,
        widths,
        default_width: missing_width,
    }
}

fn apply_font_descriptor(
    doc: &Document,
    dict: &Dictionary,
    is_bold: &mut bool,
    is_italic: &mut bool,
    is_monospace: &mut bool,
    missing_width: &mut f32,
) {
    let Some(fd) = dict.get(b"FontDescriptor").ok().and_then(|o| resolve_dict(doc, o)) else {
        return;
    };
    let flags = fd.get(b"Flags").ok().and_then(object_as_f32).unwrap_or(0.0) as u32;
    *is_monospace |= (flags & 1) != 0;
    *is_italic |= (flags & 64) != 0;
    *is_bold |= (flags & (1 << 18)) != 0
        || fd.get(b"FontWeight").ok().and_then(object_as_f32).is_some_and(|w| w >= 600.0);
    if let Some(mw) = fd.get(b"MissingWidth").ok().and_then(object_as_f32).filter(|&w| w > 0.0) {
        *missing_width = mw;
    }
}

fn resolve_font_encoding(
    doc: &Document,
    dict: &Dictionary,
    base_font: &str,
) -> (HashMap<u8, char>, bool) {
    let encoding_obj = dict.get(b"Encoding").ok();
    let encoding_name = encoding_obj.and_then(|o| o.as_name().ok());
    let is_identity = matches!(encoding_name, Some(b"Identity-H") | Some(b"Identity-V"));
    let tex_ot1 = is_tex_ot1_font(base_font);
    let mut code_table = match encoding_name {
        Some(b"MacRomanEncoding") => mac_roman_map(),
        Some(b"StandardEncoding") => standard_encoding_map(),
        Some(b"WinAnsiEncoding") => win_ansi_map(),
        None if tex_ot1 => tex_ot1_map(),
        _ => win_ansi_map(),
    };
    if let Some(enc_dict) = encoding_obj.and_then(|o| resolve_dict(doc, o)) {
        match enc_dict.get(b"BaseEncoding").ok().and_then(|o| o.as_name().ok()) {
            Some(b"MacRomanEncoding") => code_table = mac_roman_map(),
            Some(b"StandardEncoding") => code_table = standard_encoding_map(),
            Some(b"WinAnsiEncoding") => code_table = win_ansi_map(),
            None if tex_ot1 => code_table = tex_ot1_map(),
            _ => {}
        }
        if let Some(diffs) = enc_dict.get(b"Differences").ok().and_then(|o| resolve_array(doc, o)) {
            apply_encoding_differences(diffs, &mut code_table);
        }
    }
    (code_table, is_identity)
}

fn is_tex_ot1_font(base_font: &str) -> bool {
    let bare = base_font
        .split_once('+')
        .map(|(_, rest)| rest)
        .unwrap_or(base_font)
        .to_ascii_lowercase();
    if bare.starts_with("cmtt")
        || bare.starts_with("sftt")
        || bare.starts_with("cmmi")
        || bare.starts_with("cmsy")
        || bare.starts_with("cmex")
    {
        return false;
    }
    [
        "cmr", "cmbx", "cmti", "cmsl", "cmss", "cmcsc", "sfrm", "sfbx", "sfti", "sfsl", "sfss",
        "sfcc",
    ]
    .iter()
    .any(|p| bare.starts_with(p))
}

fn resolve_font_widths(
    doc: &Document,
    dict: &Dictionary,
    subtype: &[u8],
    missing_width: &mut f32,
) -> HashMap<u32, f32> {
    let mut widths = HashMap::new();
    if let (Some(first_char), Some(w_arr)) = (
        dict.get(b"FirstChar").ok().and_then(object_as_f32).map(|v| v as u32),
        dict.get(b"Widths").ok().and_then(|o| resolve_array(doc, o)),
    ) {
        for (i, obj) in w_arr.iter().enumerate() {
            if let Some(w) = object_as_f32(obj) {
                widths.insert(first_char + i as u32, w);
            }
        }
    }
    if subtype == b"Type0" {
        if let Some(cid_dict) = dict
            .get(b"DescendantFonts")
            .ok()
            .and_then(|o| resolve_array(doc, o))
            .and_then(|arr| arr.first().and_then(|o| resolve_dict(doc, o)))
        {
            if let Some(dw) = cid_dict.get(b"DW").ok().and_then(object_as_f32) {
                *missing_width = dw;
            }
            if let Some(w_arr) = cid_dict.get(b"W").ok().and_then(|o| resolve_array(doc, o)) {
                parse_cid_widths(doc, w_arr, &mut widths);
            }
        }
    }
    widths
}

fn decode_and_measure(font: &PdfFontInfo, bytes: &[u8], gs: &GraphicsState) -> (String, f32) {
    let mut out = String::with_capacity(bytes.len());
    let mut adv_t = 0.0f32;
    let abs_size = gs.font_size.abs().max(0.01);

    if font.is_two_byte && bytes.len() >= 2 && bytes.len().is_multiple_of(2) {
        for chunk in bytes.as_chunks::<2>().0 {
            let code = u16::from_be_bytes([chunk[0], chunk[1]]) as u32;
            let raw_mapped = font
                .to_unicode
                .get(&code)
                .cloned()
                .unwrap_or_else(|| {
                    if !font.to_unicode.is_empty() {
                        "\u{FFFD}".to_string()
                    } else if let Some(ch) = char::from_u32(code) {
                        ch.to_string()
                    } else {
                        "\u{FFFD}".to_string()
                    }
                });
            let mapped = normalize_pdf_glyph_str(&raw_mapped);
            let w_units = font.widths.get(&code).copied().unwrap_or(font.default_width);
            let mut w_t = (w_units / 1000.0) * abs_size + gs.tc;
            if mapped == " " {
                w_t += gs.tw;
            }
            adv_t += w_t * gs.th;
            out.push_str(&mapped);
        }
    } else {
        for &b in bytes {
            let code = b as u32;
            let raw_mapped = font.to_unicode.get(&code).cloned().unwrap_or_else(|| {
                font.code_table
                    .get(&b)
                    .copied()
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "\u{FFFD}".to_string())
            });
            let mapped = normalize_pdf_glyph_str(&raw_mapped);
            let w_units = font.widths.get(&code).copied().unwrap_or(font.default_width);
            let mut w_t = (w_units / 1000.0) * abs_size + gs.tc;
            if mapped == " " {
                w_t += gs.tw;
            }
            adv_t += w_t * gs.th;
            out.push_str(&mapped);
        }
    }

    (out, adv_t)
}

fn normalize_pdf_glyph_str(s: &str) -> String {
    let needs_norm = s.chars().any(|c| {
        matches!(
            c,
            '\t' | '\u{00A0}' | '\u{FB00}'..='\u{FB06}'
        )
    });
    if !needs_norm {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\t' | '\u{00A0}' => out.push(' '),
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' => out.push_str("ft"),
            '\u{FB06}' => out.push_str("st"),
            other => out.push(other),
        }
    }
    out
}

fn parse_cid_widths(doc: &Document, w_arr: &[Object], out: &mut HashMap<u32, f32>) {
    let mut i = 0;
    while i < w_arr.len() {
        let Some(c_first) = object_as_f32(&w_arr[i]).map(|v| v as u32) else {
            break;
        };
        i += 1;
        if i >= w_arr.len() {
            break;
        }
        if let Some(arr) = resolve_array(doc, &w_arr[i]) {
            for (offset, val) in arr.iter().enumerate() {
                if let Some(w) = object_as_f32(val) {
                    out.insert(c_first + offset as u32, w);
                }
            }
            i += 1;
        } else if i + 1 < w_arr.len() {
            if let (Some(c_last), Some(w)) = (object_as_f32(&w_arr[i]), object_as_f32(&w_arr[i + 1])) {
                let end = (c_last as u32).min(c_first.saturating_add(4096));
                for c in c_first..=end {
                    out.insert(c, w);
                }
            }
            i += 2;
        } else {
            break;
        }
    }
}

fn parse_tounicode_cmap(raw: &[u8]) -> (HashMap<u32, String>, bool) {
    let text = String::from_utf8_lossy(raw);
    let mut map = HashMap::new();
    let mut two_byte = false;

    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.ends_with("beginbfchar") {
            for inner in lines.by_ref() {
                let l = inner.trim();
                if l == "endbfchar" {
                    break;
                }
                let tokens = extract_hex_tokens(l);
                for pair in tokens.as_chunks::<2>().0 {
                    if pair[0].len() >= 4 {
                        two_byte = true;
                    }
                    if let (Ok(code), Some(s)) =
                        (u32::from_str_radix(pair[0], 16), decode_utf16be_hex(pair[1]))
                    {
                        map.insert(code, s);
                    }
                }
            }
        } else if trimmed.ends_with("beginbfrange") {
            for inner in lines.by_ref() {
                let l = inner.trim();
                if l == "endbfrange" {
                    break;
                }
                let tokens = extract_hex_tokens(l);
                if tokens.len() >= 3 {
                    if tokens[0].len() >= 4 {
                        two_byte = true;
                    }
                    if let (Ok(start), Ok(end)) = (
                        u32::from_str_radix(tokens[0], 16),
                        u32::from_str_radix(tokens[1], 16),
                    ) {
                        if l.contains('[') {
                            for (offset, dst) in tokens[2..].iter().enumerate() {
                                let code = start.saturating_add(offset as u32);
                                if code > end {
                                    break;
                                }
                                if let Some(s) = decode_utf16be_hex(dst) {
                                    map.insert(code, s);
                                }
                            }
                        } else if let Ok(base_cp) = u32::from_str_radix(tokens[2], 16) {
                            let span = end.saturating_sub(start).min(2048);
                            for offset in 0..=span {
                                if let Some(ch) = char::from_u32(base_cp + offset) {
                                    map.insert(start + offset, ch.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    (map, two_byte)
}

fn extract_hex_tokens(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(s) = rest.find('<') {
        rest = &rest[s + 1..];
        if let Some(e) = rest.find('>') {
            let tok = rest[..e].trim();
            if !tok.is_empty() {
                out.push(tok);
            }
            rest = &rest[e + 1..];
        } else {
            break;
        }
    }
    out
}

fn decode_utf16be_hex(hex: &str) -> Option<String> {
    let clean: String = hex.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.len() < 2 || !clean.len().is_multiple_of(2) {
        return None;
    }
    if clean.len() == 2 {
        let byte = u8::from_str_radix(&clean, 16).ok()?;
        return Some((byte as char).to_string());
    }
    let mut units = Vec::with_capacity(clean.len() / 4);
    for chunk in clean.as_bytes().as_chunks::<4>().0 {
        let s = std::str::from_utf8(chunk).ok()?;
        units.push(u16::from_str_radix(s, 16).ok()?);
    }
    String::from_utf16(&units).ok()
}

fn apply_encoding_differences(diffs: &[Object], table: &mut HashMap<u8, char>) {
    let mut current_code = 0u32;
    for obj in diffs {
        if let Some(n) = object_as_f32(obj) {
            current_code = n.max(0.0) as u32;
        } else if let Ok(name) = obj.as_name() {
            if current_code <= 255 {
                if let Some(ch) = glyph_name_to_char(name) {
                    table.insert(current_code as u8, ch);
                }
            }
            current_code += 1;
        }
    }
}

fn glyph_name_to_char(name: &[u8]) -> Option<char> {
    let s = std::str::from_utf8(name).ok()?;
    if s.len() == 1 {
        return s.chars().next();
    }
    if let Some(hex) = s.strip_prefix("uni") {
        if hex.len() == 4 {
            return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
        }
    }
    match s {
        "space" => Some(' '),
        "exclam" => Some('!'),
        "quotedbl" => Some('"'),
        "numbersign" => Some('#'),
        "dollar" => Some('$'),
        "percent" => Some('%'),
        "ampersand" => Some('&'),
        "quotesingle" => Some('\''),
        "parenleft" => Some('('),
        "parenright" => Some(')'),
        "asterisk" => Some('*'),
        "plus" => Some('+'),
        "comma" => Some(','),
        "hyphen" | "minus" => Some('-'),
        "period" => Some('.'),
        "slash" => Some('/'),
        "zero" => Some('0'),
        "one" => Some('1'),
        "two" => Some('2'),
        "three" => Some('3'),
        "four" => Some('4'),
        "five" => Some('5'),
        "six" => Some('6'),
        "seven" => Some('7'),
        "eight" => Some('8'),
        "nine" => Some('9'),
        "colon" => Some(':'),
        "semicolon" => Some(';'),
        "less" => Some('<'),
        "equal" => Some('='),
        "greater" => Some('>'),
        "question" => Some('?'),
        "at" => Some('@'),
        "bracketleft" => Some('['),
        "backslash" => Some('\\'),
        "bracketright" => Some(']'),
        "underscore" => Some('_'),
        "grave" => Some('`'),
        "braceleft" => Some('{'),
        "bar" => Some('|'),
        "braceright" => Some('}'),
        "asciitilde" => Some('~'),
        "quoteleft" => Some('\u{2018}'),
        "quoteright" => Some('\u{2019}'),
        "quotedblleft" => Some('\u{201C}'),
        "quotedblright" => Some('\u{201D}'),
        "endash" => Some('\u{2013}'),
        "emdash" => Some('\u{2014}'),
        "bullet" => Some('\u{2022}'),
        "ellipsis" => Some('\u{2026}'),
        "exclamdown" => Some('¡'),
        "questiondown" => Some('¿'),
        "ae" => Some('æ'),
        "AE" => Some('Æ'),
        "oe" => Some('œ'),
        "OE" => Some('Œ'),
        "oslash" => Some('ø'),
        "Oslash" => Some('Ø'),
        "germandbls" => Some('ß'),
        "dotlessi" => Some('ı'),
        "guilsinglleft" => Some('‹'),
        "guilsinglright" => Some('›'),
        "guillemotleft" => Some('«'),
        "guillemotright" => Some('»'),
        "quotedblbase" => Some('„'),
        "quotesinglbase" => Some('‚'),
        "dagger" => Some('†'),
        "daggerdbl" => Some('‡'),
        "section" => Some('§'),
        "paragraph" => Some('¶'),
        "copyright" => Some('©'),
        "registered" => Some('®'),
        "trademark" => Some('™'),
        "degree" => Some('°'),
        "plusminus" => Some('±'),
        "multiply" => Some('×'),
        "divide" => Some('÷'),
        "onehalf" => Some('½'),
        "onequarter" => Some('¼'),
        "threequarters" => Some('¾'),
        "fi" | "f_i" => Some('\u{FB01}'),
        "fl" | "f_l" => Some('\u{FB02}'),
        "ff" | "f_f" => Some('\u{FB00}'),
        "ffi" | "f_f_i" => Some('\u{FB03}'),
        "ffl" | "f_f_l" => Some('\u{FB04}'),
        _ => None,
    }
}

fn tex_ot1_map() -> HashMap<u8, char> {
    let mut map = HashMap::with_capacity(128);
    const OT1_LOW: &[(u8, char)] = &[
        (0x00, 'Γ'),
        (0x01, 'Δ'),
        (0x02, 'Θ'),
        (0x03, 'Λ'),
        (0x04, 'Ξ'),
        (0x05, 'Π'),
        (0x06, 'Σ'),
        (0x07, 'Υ'),
        (0x08, 'Φ'),
        (0x09, 'Ψ'),
        (0x0A, 'Ω'),
        (0x0B, '\u{FB00}'),
        (0x0C, '\u{FB01}'),
        (0x0D, '\u{FB02}'),
        (0x0E, '\u{FB03}'),
        (0x0F, '\u{FB04}'),
        (0x10, 'ı'),
        (0x11, 'ȷ'),
        (0x12, '`'),
        (0x13, '´'),
        (0x14, 'ˇ'),
        (0x15, '˘'),
        (0x16, '¯'),
        (0x17, '˚'),
        (0x18, '¸'),
        (0x19, 'ß'),
        (0x1A, 'æ'),
        (0x1B, 'œ'),
        (0x1C, 'ø'),
        (0x1D, 'Æ'),
        (0x1E, 'Œ'),
        (0x1F, 'Ø'),
    ];
    for &(b, c) in OT1_LOW {
        map.insert(b, c);
    }
    for b in 0x20u8..=0x7Eu8 {
        map.insert(b, b as char);
    }
    const OT1_PUNCT: &[(u8, char)] = &[
        (0x22, '”'),
        (0x27, '’'),
        (0x3C, '¡'),
        (0x3E, '¿'),
        (0x5C, '“'),
        (0x5E, 'ˆ'),
        (0x5F, '˙'),
        (0x60, '‘'),
        (0x7B, '–'),
        (0x7C, '—'),
        (0x7D, '˝'),
        (0x7E, '˜'),
    ];
    for &(b, c) in OT1_PUNCT {
        map.insert(b, c);
    }
    map
}

fn standard_encoding_map() -> HashMap<u8, char> {
    let mut map = win_ansi_map();
    const STD_EXTRA: &[(u8, char)] = &[
        (0x27, '’'),
        (0x60, '‘'),
        (0xA1, '¡'),
        (0xA4, '⁄'),
        (0xA9, '’'),
        (0xAA, '“'),
        (0xAB, '«'),
        (0xAC, '‹'),
        (0xAD, '›'),
        (0xAE, '\u{FB01}'),
        (0xAF, '\u{FB02}'),
        (0xB1, '–'),
        (0xB2, '†'),
        (0xB3, '‡'),
        (0xB4, '·'),
        (0xB6, '¶'),
        (0xB7, '•'),
        (0xB8, '‚'),
        (0xB9, '„'),
        (0xBA, '”'),
        (0xBB, '»'),
        (0xBC, '…'),
        (0xBD, '‰'),
        (0xBF, '¿'),
        (0xD0, '—'),
        (0xE1, 'Æ'),
        (0xF1, 'æ'),
        (0xF5, 'ı'),
        (0xF8, 'ø'),
        (0xFA, 'œ'),
        (0xFB, 'ß'),
    ];
    for &(b, c) in STD_EXTRA {
        map.insert(b, c);
    }
    map
}

fn win_ansi_map() -> HashMap<u8, char> {
    let mut map = HashMap::with_capacity(224);
    for b in 0x20u8..=0x7E {
        map.insert(b, b as char);
    }
    for b in 0xA0u8..=0xFF {
        map.insert(b, char::from_u32(b as u32).unwrap_or(' '));
    }
    const CP1252_EXTRA: &[(u8, char)] = &[
        (0x80, '€'),
        (0x82, '‚'),
        (0x83, 'ƒ'),
        (0x84, '„'),
        (0x85, '…'),
        (0x86, '†'),
        (0x87, '‡'),
        (0x88, 'ˆ'),
        (0x89, '‰'),
        (0x8A, 'Š'),
        (0x8B, '‹'),
        (0x8C, 'Œ'),
        (0x8E, 'Ž'),
        (0x91, '‘'),
        (0x92, '’'),
        (0x93, '“'),
        (0x94, '”'),
        (0x95, '•'),
        (0x96, '–'),
        (0x97, '—'),
        (0x98, '˜'),
        (0x99, '™'),
        (0x9A, 'š'),
        (0x9B, '›'),
        (0x9C, 'œ'),
        (0x9E, 'ž'),
        (0x9F, 'Ÿ'),
    ];
    for &(b, c) in CP1252_EXTRA {
        map.insert(b, c);
    }
    map
}

fn mac_roman_map() -> HashMap<u8, char> {
    let mut map = win_ansi_map();
    const MAC_EXTRA: &[(u8, char)] = &[
        (0xD0, '–'),
        (0xD1, '—'),
        (0xD2, '“'),
        (0xD3, '”'),
        (0xD4, '‘'),
        (0xD5, '’'),
        (0xC9, '…'),
        (0xA5, '•'),
    ];
    for &(b, c) in MAC_EXTRA {
        map.insert(b, c);
    }
    map
}

// ---------------------------------------------------------------------------
// Low-level Geometry, Box & Object Helpers
// ---------------------------------------------------------------------------

fn read_page_box(doc: &Document, page_id: ObjectId) -> (f32, f32, f32, f32) {
    let mut cur = Some(page_id);
    let mut crop_box = None;
    let mut media_box = None;
    let mut guard = 0;

    while let Some(id) = cur {
        if guard > 32 {
            break;
        }
        guard += 1;
        let Ok(dict) = doc.get_dictionary(id) else {
            break;
        };
        if crop_box.is_none() {
            if let Ok(cb) = dict.get(b"CropBox") {
                crop_box = parse_box(doc, cb);
            }
        }
        if media_box.is_none() {
            if let Ok(mb) = dict.get(b"MediaBox") {
                media_box = parse_box(doc, mb);
            }
        }
        if crop_box.is_some() || media_box.is_some() {
            break;
        }
        cur = dict.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
    }

    crop_box.or(media_box).unwrap_or((0.0, 0.0, 612.0, 792.0))
}

fn parse_box(doc: &Document, obj: &Object) -> Option<(f32, f32, f32, f32)> {
    let arr = resolve_array(doc, obj)?;
    if arr.len() < 4 {
        return None;
    }
    let x0 = object_as_f32(&arr[0])?;
    let y0 = object_as_f32(&arr[1])?;
    let x1 = object_as_f32(&arr[2])?;
    let y1 = object_as_f32(&arr[3])?;
    Some((x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()))
}

fn read_matrix(ops: &[Object]) -> Option<[f32; 6]> {
    if ops.len() < 6 {
        return None;
    }
    Some([
        object_as_f32(&ops[0])?,
        object_as_f32(&ops[1])?,
        object_as_f32(&ops[2])?,
        object_as_f32(&ops[3])?,
        object_as_f32(&ops[4])?,
        object_as_f32(&ops[5])?,
    ])
}

fn mul_matrix(a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn apply_point(m: [f32; 6], x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn object_as_f32(obj: &Object) -> Option<f32> {
    match obj {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(f) => Some(*f),
        _ => None,
    }
}

fn resolve_dict<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Dictionary> {
    match obj {
        Object::Dictionary(d) => Some(d),
        Object::Reference(id) => doc.get_dictionary(*id).ok(),
        _ => None,
    }
}

fn resolve_array<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a [Object]> {
    match obj {
        Object::Array(a) => Some(a.as_slice()),
        Object::Reference(id) => doc.get_object(*id).ok()?.as_array().ok().map(|v| v.as_slice()),
        _ => None,
    }
}

fn resolve_stream_bytes(doc: &Document, obj: &Object) -> Option<Vec<u8>> {
    let stream = match obj {
        Object::Stream(s) => s,
        Object::Reference(id) => doc.get_object(*id).ok()?.as_stream().ok()?,
        _ => return None,
    };
    Some(
        stream
            .decompressed_content()
            .unwrap_or_else(|_| stream.content.clone()),
    )
}

fn resolve_bytes(doc: &Document, obj: &Object) -> Result<Vec<u8>> {
    match obj {
        Object::String(b, _) | Object::Name(b) => Ok(b.clone()),
        Object::Reference(id) => resolve_bytes(doc, doc.get_object(*id)?),
        _ => anyhow::bail!("Not a PDF byte object"),
    }
}

fn decode_pdf_text_string(doc: &Document, obj: &Object) -> Option<String> {
    let bytes = resolve_bytes(doc, obj).ok()?;
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let mut units = Vec::with_capacity((bytes.len() - 2) / 2);
        for chunk in bytes[2..].as_chunks::<2>().0 {
            units.push(u16::from_be_bytes([chunk[0], chunk[1]]));
        }
        String::from_utf16(&units).ok()
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        let mut units = Vec::with_capacity((bytes.len() - 2) / 2);
        for chunk in bytes[2..].as_chunks::<2>().0 {
            units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
        }
        String::from_utf16(&units).ok()
    } else if let Ok(s) = std::str::from_utf8(&bytes) {
        Some(s.to_string())
    } else {
        let win = win_ansi_map();
        Some(
            bytes
                .iter()
                .map(|&b| win.get(&b).copied().unwrap_or(b as char))
                .collect(),
        )
    }
}

pub(crate) fn sanitize_metadata_text(raw: &str, is_title: bool) -> Option<String> {
    if raw.chars().any(|c| {
        c == '\u{FFFD}'
            || ((c as u32) < 0x20 && c != ' ' && c != '\t' && c != '\n' && c != '\r')
            || ('\u{007F}'..='\u{009F}').contains(&c)
    }) {
        return None;
    }

    let cleaned = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return None;
    }

    let lower = cleaned.to_ascii_lowercase();
    if is_title {
        const GENERIC_TITLES: &[&str] = &[
            "untitled",
            "untitled document",
            "no title",
            "document",
            "microsoft word",
            "writer",
            "pages",
            "powerpoint",
        ];
        if GENERIC_TITLES.contains(&lower.as_str())
            || lower.ends_with(".pdf")
            || lower.ends_with(".doc")
            || lower.ends_with(".docx")
            || lower.ends_with(".dvi")
            || lower.ends_with(".tex")
        {
            return None;
        }
    }

    let non_ws: Vec<char> = cleaned.chars().filter(|c| !c.is_whitespace()).collect();
    if non_ws.is_empty() {
        return None;
    }
    let latin1_mojibake = non_ws
        .iter()
        .filter(|&&c| ('\u{00A1}'..='\u{00FF}').contains(&c))
        .count();
    let weird_punct = non_ws
        .iter()
        .filter(|&&c| {
            !c.is_alphanumeric()
                && !matches!(
                    c,
                    '-' | '–' | '—' | '\'' | '’' | '"' | '“' | '”' | ':' | ';' | ',' | '.' | '&'
                        | '!' | '?' | '(' | ')' | '+'
                )
        })
        .count();

    if latin1_mojibake * 4 > non_ws.len() || weird_punct * 4 > non_ws.len() {
        return None;
    }
    if non_ws.len() >= 4 {
        let letters = non_ws.iter().filter(|c| c.is_alphabetic()).count();
        if letters * 2 < non_ws.len()
            && non_ws.iter().filter(|c| c.is_alphanumeric()).count() * 2 < non_ws.len()
        {
            return None;
        }
        let ascii_alpha: Vec<char> = non_ws
            .iter()
            .copied()
            .filter(|c| c.is_ascii_alphabetic())
            .collect();
        if ascii_alpha.len() >= 6 && ascii_alpha.len() * 2 >= non_ws.len() {
            let vowels = ascii_alpha
                .iter()
                .filter(|c| matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y'))
                .count();
            if vowels == 0 {
                return None;
            }
        }
    }

    Some(cleaned)
}

pub(crate) fn clean_human_title(raw: &str) -> String {
    let mut normalized = raw.replace('_', " ").trim().to_string();
    if !normalized.contains(' ') && normalized.contains('-') {
        normalized = normalized.replace('-', " ");
    }
    let collapsed = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return "Untitled".to_string();
    }

    let has_lower = collapsed.chars().any(|c| c.is_lowercase());
    let has_upper = collapsed.chars().any(|c| c.is_uppercase());
    if has_lower && has_upper {
        return collapsed;
    }

    const MINOR: &[&str] = &[
        "a", "an", "and", "at", "but", "by", "for", "from", "in", "nor", "of", "on", "or", "the",
        "to", "with",
    ];
    let words: Vec<&str> = collapsed.split(' ').collect();
    let last_idx = words.len().saturating_sub(1);
    let mut out = Vec::with_capacity(words.len());
    for (idx, w) in words.iter().enumerate() {
        let low = w.to_ascii_lowercase();
        if idx > 0 && idx < last_idx && MINOR.contains(&low.as_str()) {
            out.push(low);
        } else {
            let mut chars = low.chars();
            let mut title_w = String::with_capacity(low.len());
            if let Some(first) = chars.next() {
                for up in first.to_uppercase() {
                    title_w.push(up);
                }
                title_w.push_str(chars.as_str());
            }
            out.push(title_w);
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::content::Operation;
    use lopdf::{dictionary, Stream};

    #[test]
    fn lopdf_extract_reads_synthetic_multiline_pdf_cleanly() -> Result<()> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica-Bold",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! {
                "F1" => font_id,
            },
        });
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 14.into()]),
                Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 72.into(), 720.into()]),
                Operation::new("Tj", vec![Object::string_literal("Chapter One Heading")]),
                Operation::new("Td", vec![0.into(), (-28).into()]),
                Operation::new("Tj", vec![Object::string_literal("First body line.")]),
                Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode()?));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => content_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let dir = std::env::temp_dir().join(format!("vellum_lopdf_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let pdf_path = dir.join("synthetic.pdf");
        doc.save(&pdf_path)?;

        let backend = LopdfBackend::open(&pdf_path)?;
        assert_eq!(backend.page_count()?, 1);
        let raw = backend.extract_page_geometry(0)?;
        assert_eq!(raw.spans.len(), 2);
        assert_eq!(raw.spans[0].text, "Chapter One Heading");
        assert!(raw.spans[0].is_bold);
        assert_eq!(raw.spans[1].text, "First body line.");
        // First line y=720 should appear higher on page (smaller top-left norm y0) than y=692.
        assert!(raw.spans[0].rect.y0 < raw.spans[1].rect.y0);

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn lopdf_extract_preserves_tab_mapped_spaces_from_tounicode() -> Result<()> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let cmap = b"begincmap\n1 beginbfrange\n<0003><0003><0009>\n<0041><005A><0041>\nendbfrange\nendcmap";
        let cmap_id = doc.add_object(Stream::new(dictionary! {}, cmap.to_vec()));
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type0",
            "Encoding" => "Identity-H",
            "BaseFont" => "CustomSans",
            "ToUnicode" => cmap_id,
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "G3" => font_id },
        });
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["G3".into(), 12.into()]),
                Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 72.into(), 700.into()]),
                Operation::new("Tj", vec![Object::string_literal(&[0x00, 0x41][..])]),
                Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 78.into(), 700.into()]),
                Operation::new("Tj", vec![Object::string_literal(&[0x00, 0x03][..])]),
                Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 81.into(), 700.into()]),
                Operation::new("Tj", vec![Object::string_literal(&[0x00, 0x42][..])]),
                Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode()?));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => content_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let dir = std::env::temp_dir().join(format!("vellum_lopdf_tab_{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let pdf_path = dir.join("tab_space.pdf");
        doc.save(&pdf_path)?;

        let backend = LopdfBackend::open(&pdf_path)?;
        let raw = backend.extract_page_geometry(0)?;
        let joined: String = raw.spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, "A B");

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn tex_ot1_decodes_ligatures_quotes_and_dashes_cleanly() -> Result<()> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "KJHGFD+CMR10",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
        });
        let bytes: Vec<u8> = vec![0x5C, b'N', b'e', b' ', b'i', b'n', 0x0D, b'u', b'e', b'n', b'c', b'e', b' ', 0x0C, b'r', b's', b't', b' ', 0x7C, b' ', 0x0B];
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 11.into()]),
                Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 72.into(), 700.into()]),
                Operation::new("Tj", vec![Object::string_literal(bytes)]),
                Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode()?));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => content_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let dir = std::env::temp_dir().join(format!("vellum_lopdf_ot1_{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let pdf_path = dir.join("self-reliance.pdf");
        doc.save(&pdf_path)?;

        let backend = LopdfBackend::open(&pdf_path)?;
        let raw = backend.extract_page_geometry(0)?;
        assert_eq!(raw.spans[0].text, "“Ne influence first — ff");

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn metadata_sanitizer_and_encrypted_fallback_reject_mojibake_and_clean_slugs() -> Result<()> {
        assert!(sanitize_metadata_text("àgÑBb..ìï*.=/...Ï_.N¸M...", true).is_none());
        assert!(sanitize_metadata_text("¹{.³Ó®1È©æ.ö...", true).is_none());
        assert!(sanitize_metadata_text("Untitled", true).is_none());
        assert_eq!(
            sanitize_metadata_text("  A Little Life  ", true).as_deref(),
            Some("A Little Life")
        );
        assert_eq!(
            clean_human_title("on-the-origin-of-species-charles-darwin"),
            "On the Origin of Species Charles Darwin"
        );
        assert_eq!(clean_human_title("self-reliance"), "Self Reliance");
        assert_eq!(clean_human_title("A Little Life "), "A Little Life");

        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        let info_id = doc.add_object(dictionary! {
            "Title" => Object::string_literal("àgÑBb..ìï*.=/...Ï_.N¸M"),
        });
        let encrypt_id = doc.add_object(dictionary! {
            "Filter" => "Standard",
            "V" => 4,
            "R" => 4,
            "Length" => 128,
            "P" => -4,
            "O" => Object::string_literal(&[0u8; 32][..]),
            "U" => Object::string_literal(&[0u8; 32][..]),
        });
        doc.trailer.set("Root", catalog_id);
        doc.trailer.set("Info", info_id);
        doc.trailer.set("Encrypt", encrypt_id);

        let dir = std::env::temp_dir().join(format!("vellum_lopdf_enc_{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let pdf_path = dir.join("the-count-of-monte-cristo.pdf");
        doc.save(&pdf_path)?;

        let backend = LopdfBackend::open(&pdf_path)?;
        assert!(backend.decryption_failed());
        let (title, author) = backend.extract_title_and_author("the-count-of-monte-cristo");
        assert_eq!(title, "The Count of Monte Cristo");
        assert!(author.is_none());
        let raw = backend.extract_page_geometry(0)?;
        assert!(raw.spans.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
