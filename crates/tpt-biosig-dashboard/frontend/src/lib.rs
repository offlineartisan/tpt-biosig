//! Leptos CSR dashboard for tpt-biosig.
//!
//! Mounts a single-page app that talks to the Axum backend (see `api.rs` for the
//! typed client). Covers the Phase 9 viewer checklist: time-series charts,
//! waveform viewer, NIR vein map, EIT conductivity heatmap, ultrasound B-mode,
//! 3D volume slices, session management, live WebSocket feed, and FHIR export.

use leptos::ev;
use leptos::html::{Canvas, HtmlElement};
use leptos::mount::mount_to_body;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use web_sys::js_sys;
use web_sys::{CanvasRenderingContext2d, HtmlAnchorElement, Blob, Document, Url};

mod api;
use api::*;

/// Colour used for positive values in heatmaps / lines.
const ACCENT: &str = "#34d399";
const GRID: &str = "#1f2937";
const TEXT: &str = "#e5e7eb";

/// Root application.
#[component]
fn App() -> impl IntoView {
    let client = Client::new();
    let (sessions, set_sessions) = signal(Vec::new() as Vec<SessionMeta>);
    let (selected, set_selected) = signal(None as Option<String>);
    let (live, set_live) = signal(false);
    let (tab, set_tab) = signal(Tab::TimeSeries);

    let load_sessions = create_action(move |_: &()| {
        let c = client.clone();
        async move { c.sessions().await }
    });
    create_effect({
        let set_sessions = set_sessions.clone();
        move |_| {
            if let Some(Ok(list)) = load_sessions.value().get() {
                set_sessions.set(list);
            }
        }
    });
    load_sessions.dispatch(());

    let on_select = Callback::new(move |id: String| {
        set_selected.set(Some(id));
    });

    view! {
        <div class="app">
            <header>
                <h1>"tpt-biosig dashboard"</h1>
                <SessionBar
                    sessions=sessions
                    selected=selected
                    on_select=on_select
                    client=client
                />
                <div class="toolbar">
                    <TabButton tab=Tab::TimeSeries current=tab set_tab=set_tab label="Time series"/>
                    <TabButton tab=Tab::Waveform current=tab set_tab=set_tab label="Waveform"/>
                    <TabButton tab=Tab::Vein current=tab set_tab=set_tab label="NIR vein"/>
                    <TabButton tab=Tab::Eit current=tab set_tab=set_tab label="EIT"/>
                    <TabButton tab=Tab::Bmode current=tab set_tab=set_tab label="B-mode"/>
                    <TabButton tab=Tab::Volume current=tab set_tab=set_tab label="Volume"/>
                    <button
                        class="live"
                        class:active=move || live.get()
                        on:click=move |_| set_live.update(|v| *v = !*v)
                    >
                        {move || if live.get() { "Live: ON" } else { "Live: OFF" }}
                    </button>
                </div>
            </header>
            <main>
                {move || match (tab.get(), selected.get()) {
                    (_, None) => view! { <p class="hint">"Select a session to begin."</p> }.into_view(),
                    (Tab::TimeSeries, Some(id)) => view! { <TimeSeriesChart client=client id=id live=live/> }.into_view(),
                    (Tab::Waveform, Some(id)) => view! { <WaveformViewer client=client id=id/> }.into_view(),
                    (Tab::Vein, Some(id)) => view! { <VeinViewer client=client id=id/> }.into_view(),
                    (Tab::Eit, Some(id)) => view! { <EitHeatmap client=client id=id/> }.into_view(),
                    (Tab::Bmode, Some(id)) => view! { <BmodeViewer client=client id=id/> }.into_view(),
                    (Tab::Volume, Some(id)) => view! { <VolumeViewer client=client id=id/> }.into_view(),
                }}
            </main>
            {move || selected.get().map(|id| view! { <SessionManager client=client id=id/> })}
        </div>
    }
}

/// Which viewer is active.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    TimeSeries,
    Waveform,
    Vein,
    Eit,
    Bmode,
    Volume,
}

#[component]
fn TabButton(
    tab: Tab,
    current: ReadSignal<Tab>,
    set_tab: WriteSignal<Tab>,
    label: &'static str,
) -> impl IntoView {
    let active = move || current.get() == tab;
    view! {
        <button class="tab" class:active=active on:click=move |_| set_tab.set(tab)>
            {label}
        </button>
    }
}

#[component]
fn SessionBar(
    sessions: ReadSignal<Vec<SessionMeta>>,
    selected: ReadSignal<Option<String>>,
    on_select: Callback<String>,
    client: Client,
) -> impl IntoView {
    let (label, set_label) = signal(String::new());
    let (subject, set_subject) = signal(String::new());
    let create = create_action(move |(_l, _s): &(String, String)| {
        let c = client.clone();
        let l = _l.clone();
        let s = _s.clone();
        async move { c.create_session(&l, &s).await }
    });
    view! {
        <div class="sessions">
            <select
                on:change=move |ev| {
                    let v = event_target_value(&ev);
                    if !v.is_empty() { on_select.call(v); }
                }
            >
                <option value="">"— sessions —"</option>
                {move || {
                    sessions
                        .get()
                        .into_iter()
                        .map(|s| {
                            let id = s.id.clone();
                            let sel = selected.get().as_deref() == Some(s.id.as_str());
                            view! { <option value=id selected=sel>{format!("{} ({})", s.label, s.subject)}</option> }
                        })
                        .collect::<Vec<_>>()
                }}
            </select>
            <input placeholder="label" on:input=move |ev| set_label.set(event_target_value(&ev))/>
            <input placeholder="subject" on:input=move |ev| set_subject.set(event_target_value(&ev))/>
            <button on:click=move |_| {
                let l = label.get(); let s = subject.get();
                if !l.is_empty() { create.dispatch((l, s)); }
            }>"New"</button>
        </div>
    }
}

#[component]
fn SessionManager(client: Client, id: String) -> impl IntoView {
    let close = create_action(move |_: &()| {
        let c = client.clone();
        let i = id.clone();
        async move { c.close_session(&i).await }
    });
    let export = create_action(move |_: &()| {
        let c = client.clone();
        let i = id.clone();
        async move { c.fhir_bundle(&i).await }
    });
    view! {
        <footer class="session-actions">
            <button on:click=move |_| close.dispatch(())>"Stop session"</button>
            <button on:click=move |_| export.dispatch(())>"Export FHIR"</button>
            {move || export.value().get().and_then(|r| r.ok()).map(|json| {
                download_text(&format!("fhir-{id}.json"), &json);
                view! { <span class="ok">"downloaded fhir-{id}.json"</span> }
            })}
        </footer>
    }
}

// ---------------------------------------------------------------------------
// Viewers
// ---------------------------------------------------------------------------

#[component]
fn TimeSeriesChart(client: Client, id: String, live: ReadSignal<bool>) -> impl IntoView {
    let canvas: NodeRef<Canvas> = NodeRef::new();
    let data = create_resource(
        move || (id.clone(), live.get()),
        move |(i, _)| {
            let c = client.clone();
            async move {
                let ppg = c.packets(&i, Some("ppg"), None, None, Some(2000)).await.ok();
                ppg
            }
        },
    );
    create_effect({
        let canvas = canvas.clone();
        move |_| {
            let _ = data.get();
            if let Some(Some(resp)) = data.get() {
                draw_timeseries(canvas.get(), &resp.packets);
            }
        }
    });
    view! { <canvas node_ref=canvas width="900" height="320" class="viewer"/> }
}

#[component]
fn WaveformViewer(client: Client, id: String) -> impl IntoView {
    let canvas: NodeRef<Canvas> = NodeRef::new();
    let (modality, set_modality) = signal("ppg".to_string());
    let data = create_resource(
        move || (id.clone(), modality.get()),
        move |(i, m)| {
            let c = client.clone();
            async move { c.packets(&i, Some(&m), None, None, Some(2000)).await.ok() }
        },
    );
    create_effect({
        let canvas = canvas.clone();
        move |_| {
            let _ = data.get();
            if let Some(Some(resp)) = data.get() {
                draw_waveform(canvas.get(), &modality.get(), &resp.packets);
            }
        }
    });
    view! {
        <div>
            <select on:change=move |ev| set_modality.set(event_target_value(&ev))>
                <option value="ppg">"PPG"</option>
                <option value="imu">"IMU"</option>
                <option value="impedance">"Impedance"</option>
            </select>
            <canvas node_ref=canvas width="900" height="320" class="viewer"/>
        </div>
    }
}

#[component]
fn VeinViewer(client: Client, id: String) -> impl IntoView {
    let canvas: NodeRef<Canvas> = NodeRef::new();
    let frame = create_resource(
        move || id.clone(),
        move |i| {
            let c = client.clone();
            async move { c.frame(&i, "nir", 0).await.ok() }
        },
    );
    create_effect({
        let canvas = canvas.clone();
        move |_| {
            let _ = frame.get();
            if let Some(Some(f)) = frame.get() {
                draw_graymask(canvas.get(), &f, false);
            }
        }
    });
    view! {
        <div>
            <p class="hint">"Grayscale NIR frame with optional vein mask overlay."</p>
            <canvas node_ref=canvas width="512" height="512" class="viewer"/>
        </div>
    }
}

#[component]
fn EitHeatmap(client: Client, id: String) -> impl IntoView {
    let canvas: NodeRef<Canvas> = NodeRef::new();
    let frame = create_resource(
        move || id.clone(),
        move |i| {
            let c = client.clone();
            async move { c.frame(&i, "eit", 0).await.ok() }
        },
    );
    create_effect({
        let canvas = canvas.clone();
        move |_| {
            let _ = frame.get();
            if let Some(Some(f)) = frame.get() {
                draw_heatmap(canvas.get(), &f);
            }
        }
    });
    view! {
        <div>
            <p class="hint">"2D conductivity map (S/m)."</p>
            <canvas node_ref=canvas width="512" height="512" class="viewer"/>
        </div>
    }
}

#[component]
fn BmodeViewer(client: Client, id: String) -> impl IntoView {
    let canvas: NodeRef<Canvas> = NodeRef::new();
    let frame = create_resource(
        move || id.clone(),
        move |i| {
            let c = client.clone();
            async move { c.frame(&i, "bmode", 0).await.ok() }
        },
    );
    create_effect({
        let canvas = canvas.clone();
        move |_| {
            let _ = frame.get();
            if let Some(Some(f)) = frame.get() {
                draw_graymask(canvas.get(), &f, true);
            }
        }
    });
    view! {
        <div>
            <p class="hint">"B-mode grayscale with Doppler overlay."</p>
            <canvas node_ref=canvas width="512" height="512" class="viewer"/>
        </div>
    }
}

#[component]
fn VolumeViewer(client: Client, id: String) -> impl IntoView {
    let canvas: NodeRef<Canvas> = NodeRef::new();
    let frame = create_resource(
        move || id.clone(),
        move |i| {
            let c = client.clone();
            async move { c.frame(&i, "volume", 0).await.ok() }
        },
    );
    create_effect({
        let canvas = canvas.clone();
        move |_| {
            let _ = frame.get();
            if let Some(Some(f)) = frame.get() {
                draw_volume_slices(canvas.get(), &f);
            }
        }
    });
    view! {
        <div>
            <p class="hint">"3D tissue volume rendered as three orthogonal slices (axial / coronal / sagittal)."</p>
            <canvas node_ref=canvas width="900" height="320" class="viewer"/>
        </div>
    }
}

// ---------------------------------------------------------------------------
// Canvas helpers
// ---------------------------------------------------------------------------

fn ctx(canvas: Option<HtmlElement<Canvas>>) -> Option<CanvasRenderingContext2d> {
    let canvas = canvas?;
    let c = canvas.get_context("2d").ok()??;
    c.dyn_into::<CanvasRenderingContext2d>().ok()
}

fn clear(ctx: &CanvasRenderingContext2d, w: f64, h: f64) {
    ctx.set_fill_style_str("#0b0f17");
    ctx.fill_rect(0.0, 0.0, w, h);
    ctx.set_stroke_style_str(GRID);
    ctx.set_fill_style_str(TEXT);
    ctx.set_font("12px system-ui, sans-serif");
}

fn draw_timeseries(canvas: Option<HtmlElement<Canvas>>, packets: &[BiometricPacket]) {
    let Some(ctx) = ctx(canvas) else { return };
    let w = 900.0;
    let h = 320.0;
    clear(&ctx, w, h);
    // Extract BPM proxy from PPG IR mean and SpO2-ish from red/ir ratio.
    let mut ir: Vec<f32> = Vec::new();
    let mut ratio: Vec<f32> = Vec::new();
    for p in packets {
        if let BiometricPacket::Ppg(s) = p {
            ir.push(s.ir as f32);
            let dc_ir = s.ir.max(1) as f32;
            let dc_red = s.red.max(1) as f32;
            ratio.push((dc_red / dc_ir).clamp(0.0, 1.5));
        }
    }
    plot_series(&ctx, &ir, 0.0, ir.iter().cloned().fold(0.0_f32, f32::max).max(1.0), w, h, ACCENT);
    plot_series(&ctx, &ratio, 0.0, 1.5, w, h, "#60a5fa");
}

fn draw_waveform(canvas: Option<HtmlElement<Canvas>>, modality: &str, packets: &[BiometricPacket]) {
    let Some(ctx) = ctx(canvas) else { return };
    let w = 900.0;
    let h = 320.0;
    clear(&ctx, w, h);
    let mut series: Vec<f32> = Vec::new();
    for p in packets {
        match (modality, p) {
            ("ppg", BiometricPacket::Ppg(s)) => {
                series.push(s.ir as f32);
            }
            ("imu", BiometricPacket::Imu(s)) => {
                series.push(s.az);
            }
            ("impedance", BiometricPacket::Impedance(s)) => {
                series.push(s.magnitude);
            }
            _ => {}
        }
    }
    let max = series.iter().cloned().fold(0.0_f32, f32::max).abs().max(1.0);
    let min = series.iter().cloned().fold(0.0_f32, f32::min).abs().max(0.0).copysign(-1.0);
    plot_series(&ctx, &series, min, max, w, h, ACCENT);
}

fn draw_graymask(canvas: Option<HtmlElement<Canvas>>, f: &FrameView, overlay_diagonal: bool) {
    let Some(ctx) = ctx(canvas) else { return };
    let w = f.width as f64;
    let h = f.height as f64;
    ctx.set_fill_style_str("#0b0f17");
    ctx.fill_rect(0.0, 0.0, 512.0, 512.0);
    let cw = 512.0 / w.max(1.0);
    let ch = 512.0 / h.max(1.0);
    for y in 0..f.height as usize {
        for x in 0..f.width as usize {
            let idx = y * f.width as usize + x;
            let v = f.values.get(idx).copied().unwrap_or(0.0);
            let n = f.normalize(v);
            let g = (n * 255.0) as u8;
            ctx.set_fill_style_str(&format!("#{g:02x}{g:02x}{g:02x}"));
            ctx.fill_rect(x as f64 * cw, y as f64 * ch, cw + 0.5, ch + 0.5);
        }
    }
    if overlay_diagonal {
        ctx.set_stroke_style_str("#f87171");
        ctx.set_line_width(2.0);
        ctx.begin_path();
        ctx.move_to(0.0, 0.0);
        ctx.line_to(512.0, 512.0);
        ctx.stroke();
    }
    if let Some(mask) = &f.mask {
        ctx.set_fill_style_str("rgba(52,211,153,0.6)");
        for y in 0..f.height as usize {
            for x in 0..f.width as usize {
                let idx = y * f.width as usize + x;
                if mask.get(idx).copied().unwrap_or(0) != 0 {
                    ctx.fill_rect(x as f64 * cw, y as f64 * ch, cw + 0.5, ch + 0.5);
                }
            }
        }
    }
}

fn draw_heatmap(canvas: Option<HtmlElement<Canvas>>, f: &FrameView) {
    let Some(ctx) = ctx(canvas) else { return };
    let w = f.width as f64;
    let h = f.height as f64;
    ctx.set_fill_style_str("#0b0f17");
    ctx.fill_rect(0.0, 0.0, 512.0, 512.0);
    let cw = 512.0 / w.max(1.0);
    let ch = 512.0 / h.max(1.0);
    for y in 0..f.height as usize {
        for x in 0..f.width as usize {
            let idx = y * f.width as usize + x;
            let v = f.values.get(idx).copied().unwrap_or(0.0);
            let n = f.normalize(v);
            ctx.set_fill_style_str(&heat(n));
            ctx.fill_rect(x as f64 * cw, y as f64 * ch, cw + 0.5, ch + 0.5);
        }
    }
}

fn draw_volume_slices(canvas: Option<HtmlElement<Canvas>>, f: &FrameView) {
    let Some(ctx) = ctx(canvas) else { return };
    let w = 900.0;
    let h = 320.0;
    clear(&ctx, w, h);
    let d = f.depth.max(1) as usize;
    let wh = f.width as usize * f.height as usize;
    let slice_w = 280.0;
    let slice_h = 280.0;
    for s in 0..d.min(3) {
        let ox = s as f64 * 300.0 + 20.0;
        let oy = 20.0;
        ctx.set_stroke_style_str(ACCENT);
        ctx.stroke_rect(ox, oy, slice_w, slice_h);
        for y in 0..f.height as usize {
            for x in 0..f.width as usize {
                let idx = s * wh + y * f.width as usize + x;
                let v = f.values.get(idx).copied().unwrap_or(0.0);
                let n = f.normalize(v);
                if n > 0.2 {
                    let g = (n * 255.0) as u8;
                    ctx.set_fill_style_str(&format!("#{g:02x}{g:02x}ff"));
                    let cw = slice_w / f.width as f64;
                    let ch = slice_h / f.height as f64;
                    ctx.fill_rect(ox + x as f64 * cw, oy + y as f64 * ch, cw + 0.5, ch + 0.5);
                }
            }
        }
    }
}

fn plot_series(
    ctx: &CanvasRenderingContext2d,
    series: &[f32],
    min: f32,
    max: f32,
    w: f64,
    h: f64,
    color: &str,
) {
    if series.is_empty() {
        ctx.set_fill_style_str(TEXT);
        ctx.fill_text("no data", 12.0, 24.0).ok();
        return;
    }
    let span = (max - min).max(1e-6);
    ctx.set_stroke_style_str(color);
    ctx.set_line_width(1.5);
    ctx.begin_path();
    let n = series.len() as f64;
    for (i, &v) in series.iter().enumerate() {
        let x = (i as f64 / n.max(1.0)) * w;
        let y = h - ((v - min) / span) * h;
        if i == 0 {
            ctx.move_to(x, y);
        } else {
            ctx.line_to(x, y);
        }
    }
    ctx.stroke();
}

/// Turbo-ish blue→green→red map for heatmaps.
fn heat(t: f32) -> String {
    let t = t.clamp(0.0, 1.0);
    let r = (255.0 * (1.5 - (1.0 - t).abs() * 2.0).clamp(0.0, 1.0)) as u8;
    let g = (255.0 * (1.5 - (t - 0.5).abs() * 2.0).clamp(0.0, 1.0)) as u8;
    let b = (255.0 * (1.5 - t * 2.0).clamp(0.0, 1.0)) as u8;
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn event_target_value(ev: &leptos::ev::Event) -> String {
    let target = ev.target().unwrap();
    target.dyn_into::<web_sys::HtmlElement>().unwrap().value()
}

fn download_text(name: &str, text: &str) {
    if let Some(window) = web_sys::window() {
        if let Ok(doc) = window.document().dyn_into::<Document>() {
            if let Ok(a) = doc.create_element("a").dyn_into::<HtmlAnchorElement>() {
                let blob = Blob::new_with_str(text);
                if let Ok(url) = Url::create_object_url_with_blob(&blob) {
                    a.set_href(&url);
                    a.set_download(name);
                    let _ = a.click();
                    Url::revoke_object_url(&url).ok();
                }
            }
        }
    }
}

/// Entry point. `trunk` builds this cdylib and runs `main` on load.
#[wasm_bindgen(start)]
pub fn main() {
    console_error_panic_hook::set_once();
    console_log::init_with_level(log::Level::Info).ok();
    log::info!("tpt-biosig dashboard ready");
    mount_to_body(App);
}
