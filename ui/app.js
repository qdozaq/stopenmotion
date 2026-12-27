"use strict";

// stopmotion frontend. Plain static JS, no modules/bundler.
// Backend: Tauri v2 with withGlobalTauri — invoke via window.__TAURI__.core.invoke.

// ---------------------------------------------------------------------------
// Tauri bridge
// ---------------------------------------------------------------------------

const tauri = window.__TAURI__ || {};
const tauriCore = tauri.core || {};
const invoke = (cmd, args) => tauriCore.invoke(cmd, args || {});

// Convert a filesystem path to something an <img>/<video> can load.
// Prefer Tauri's convertFileSrc (handles the asset: protocol per-OS, incl.
// Windows drive letters); fall back to a hand-built asset.localhost URL.
function fileUrl(path) {
  try {
    if (typeof tauriCore.convertFileSrc === "function") {
      return tauriCore.convertFileSrc(path);
    }
  } catch (e) { /* fall through to manual URL */ }
  // Manual fallback (Tauri v2 on macOS/Linux): asset://localhost/<encoded>,
  // where the whole path is percent-encoded (slashes included).
  return "asset://localhost/" + encodeURIComponent(String(path));
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

let state = null; // latest Project from backend

// UI-only selections (not part of the backend Project).
let selectedGuideIndex = -1;
let selectedOverlayIndex = -1;
let playing = false;
let playTimer = null;
let previewOn = false; // preview toggle state (drives the opening-camera hint)
let previewImage = null; // last decoded camera preview frame
let previewGen = 0; // increments on every toggle; stale responses are dropped
let eventsTimer = null;

// Frame image cache: path -> { img, loaded, failed }
const imageCache = new Map();
// Tinted onion-skin canvases: path + "|" + color -> HTMLCanvasElement
const tintCache = new Map();
// LRU cap for the caches above: a decoded 1080p image is ~8MB, so bound the
// number of retained entries. Maps preserve insertion order, so the first
// key is the least recently used/inserted.
const CACHE_CAP = 24;
function cacheSet(map, key, value) {
  if (map.has(key)) map.delete(key); // re-insert to refresh recency
  map.set(key, value);
  while (map.size > CACHE_CAP) {
    map.delete(map.keys().next().value);
  }
}
// Guide tick marks: guide index -> { key, ticks } (key invalidates on guide edit)
const tickCache = new Map();

async function invokeAndSetState(cmd, args) {
  try {
    state = await invoke(cmd, args);
  } catch (err) {
    console.error(cmd, "failed:", err);
    alert(cmd + " failed: " + err);
  }
  render();
  return state;
}

// ---------------------------------------------------------------------------
// Frame image loading (with placeholder on failure)
// ---------------------------------------------------------------------------

function getImage(path) {
  let entry = imageCache.get(path);
  if (!entry) {
    entry = { img: new Image(), loaded: false, failed: false };
    entry.img.onload = () => { entry.loaded = true; render(); };
    entry.img.onerror = () => { entry.failed = true; render(); };
    entry.img.src = fileUrl(path);
    cacheSet(imageCache, path, entry);
  } else {
    // Hit: refresh LRU recency.
    imageCache.delete(path);
    imageCache.set(path, entry);
  }
  return entry;
}

// Pre-render an image tinted with a solid color (for onion skins) into an
// offscreen canvas, using "source-atop" so only the image pixels get tinted.
function getTinted(path, color) {
  const key = path + "|" + color;
  let tinted = tintCache.get(key);
  if (tinted) {
    // Hit: refresh LRU recency.
    tintCache.delete(key);
    tintCache.set(key, tinted);
    return tinted;
  }
  const entry = getImage(path);
  if (!entry.loaded) return null;
  tinted = document.createElement("canvas");
  tinted.width = entry.img.naturalWidth || 1;
  tinted.height = entry.img.naturalHeight || 1;
  const tctx = tinted.getContext("2d");
  tctx.drawImage(entry.img, 0, 0);
  tctx.globalCompositeOperation = "source-atop";
  tctx.fillStyle = color;
  tctx.fillRect(0, 0, tinted.width, tinted.height);
  cacheSet(tintCache, key, tinted);
  return tinted;
}

// ---------------------------------------------------------------------------
// Canvas rendering
// ---------------------------------------------------------------------------

const canvas = document.getElementById("canvas");
const ctx = canvas.getContext("2d");
const stage = document.getElementById("stage");

function resizeCanvas() {
  const dpr = window.devicePixelRatio || 1;
  const w = stage.clientWidth;
  const h = stage.clientHeight;
  if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
  }
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
}

function drawImageScaled(img) {
  // Stretch the frame to fill the canvas (frames are captured at stage size).
  ctx.drawImage(img, 0, 0, stage.clientWidth, stage.clientHeight);
}

function drawPlaceholder() {
  const w = stage.clientWidth, h = stage.clientHeight;
  ctx.fillStyle = "#22252c";
  ctx.fillRect(w / 2 - 160, h / 2 - 40, 320, 80);
  ctx.strokeStyle = "#444a56";
  ctx.strokeRect(w / 2 - 160, h / 2 - 40, 320, 80);
  ctx.fillStyle = "#8b919c";
  ctx.font = "14px system-ui";
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText("no frame / image failed to load", w / 2, h / 2);
}

// Cubic bezier sample at t for points p0,c0,c1,p1.
function bezierPoint(p0, c0, c1, p1, t) {
  const mt = 1 - t;
  const a = mt * mt * mt, b = 3 * mt * mt * t, c = 3 * mt * t * t, d = t * t * t;
  return [
    a * p0[0] + b * c0[0] + c * c1[0] + d * p1[0],
    a * p0[1] + b * c0[1] + c * c1[1] + d * p1[1],
  ];
}

// Sample the guide curve at `count` points, in canvas pixel coordinates.
function guidePixelPoints(guide, count) {
  const w = stage.clientWidth, h = stage.clientHeight;
  const pts = [];
  for (let i = 0; i <= count; i++) {
    const t = i / count;
    const [nx, ny] = bezierPoint(guide.p0, guide.c0, guide.c1, guide.p1, t);
    pts.push([nx * w, ny * h]);
  }
  return pts;
}

function drawGuides() {
  if (!state || !state.guides) return;
  const w = stage.clientWidth, h = stage.clientHeight;

  state.guides.forEach((guide, gi) => {
    const selected = gi === selectedGuideIndex;
    ctx.strokeStyle = selected ? "#4c8dff" : "#4c8dff88";
    ctx.lineWidth = selected ? 2 : 1.5;

    // Curve: sample 64 points along the bezier.
    const pts = guidePixelPoints(guide, 64);
    ctx.beginPath();
    ctx.moveTo(pts[0][0], pts[0][1]);
    for (let i = 1; i < pts.length; i++) ctx.lineTo(pts[i][0], pts[i][1]);
    ctx.stroke();

    // Tick marks (short perpendicular lines), from cached guide_ticks.
    const cached = tickCache.get(gi);
    const key = JSON.stringify(guide);
    if (cached && cached.key === key) {
      ctx.strokeStyle = "#4c8dff";
      ctx.lineWidth = 1;
      for (const tick of cached.ticks) {
        const [px, py] = tick.point;
        const rad = (tick.angle_deg * Math.PI) / 180;
        // Perpendicular to the curve angle.
        const nx = -Math.sin(rad), ny = Math.cos(rad);
        ctx.beginPath();
        ctx.moveTo(px * w - nx * 6, py * h - ny * 6);
        ctx.lineTo(px * w + nx * 6, py * h + ny * 6);
        ctx.stroke();
      }
    }

    // Control handles + handle lines only for the selected guide.
    if (selected) {
      const handles = [guide.p0, guide.c0, guide.c1, guide.p1];
      ctx.strokeStyle = "#4c8dff55";
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(guide.p0[0] * w, guide.p0[1] * h);
      ctx.lineTo(guide.c0[0] * w, guide.c0[1] * h);
      ctx.moveTo(guide.p1[0] * w, guide.p1[1] * h);
      ctx.lineTo(guide.c1[0] * w, guide.c1[1] * h);
      ctx.stroke();
      handles.forEach((p, hi) => {
        const isControl = hi === 1 || hi === 2;
        ctx.beginPath();
        ctx.arc(p[0] * w, p[1] * h, isControl ? 5 : 7, 0, Math.PI * 2);
        ctx.fillStyle = isControl ? "#2a2e37" : "#4c8dff";
        ctx.fill();
        ctx.strokeStyle = "#d7dae0";
        ctx.stroke();
      });
    }
  });
}

// Rebuild the <video> elements so there is exactly one per overlay.
function syncOverlayVideos() {
  const layer = document.getElementById("video-layer");
  const overlays = (state && state.overlays) || [];
  // Remove extra elements, add missing ones.
  while (layer.children.length > overlays.length) {
    layer.removeChild(layer.lastChild);
  }
  while (layer.children.length < overlays.length) {
    const v = document.createElement("video");
    v.muted = true;
    v.playsInline = true;
    v.preload = "auto";
    v.src = ""; // set below per overlay
    layer.appendChild(v);
  }
  const w = stage.clientWidth, h = stage.clientHeight;
  overlays.forEach((o, i) => {
    const v = layer.children[i];
    const want = fileUrl(o.path);
    if (v.dataset.path !== o.path) {
      v.dataset.path = o.path;
      v.src = want;
    }
    // Video size: natural size once metadata is known, else a sane default.
    const vw = v.videoWidth || 320;
    const vh = v.videoHeight || 180;
    v.style.width = vw + "px";
    v.style.height = vh + "px";
    // x/y are normalized (0..1) fractions of the canvas size; the video is
    // centered on that point. scale_x/scale_y are multipliers of its size.
    const left = o.x * w - vw / 2;
    const top = o.y * h - vh / 2;
    v.style.left = "0px";
    v.style.top = "0px";
    v.style.transform =
      "translate(" + left + "px," + top + "px) " +
      "rotate(" + (o.rotation_deg || 0) + "deg) " +
      "scale(" + (o.scale_x || 1) + "," + (o.scale_y || 1) + ")";
    v.style.opacity = o.opacity != null ? o.opacity : 1;
    // Overlays track the timeline: seek, never play on their own.
    // currentTime = (cursor - start_frame) * fps_mapping / project.fps seconds.
    const cursor = state ? state.cursor : 0;
    if (cursor < (o.start_frame || 0)) {
      v.style.visibility = "hidden";
      try { v.pause(); } catch (e) { /* not loaded yet */ }
    } else {
      v.style.visibility = "visible";
      const t = Math.max(0, ((cursor - (o.start_frame || 0)) * (o.fps_mapping || 1)) / (state.fps || 12));
      if (Math.abs(v.currentTime - t) > 1e-3) {
        try { v.currentTime = t; } catch (e) { /* seek before metadata */ }
      }
      try { v.pause(); } catch (e) { /* not loaded yet */ }
    }
  });
}

// Fetch and cache tick marks for every guide (invalidated by guide edits).
function refreshGuideTicks() {
  if (!state || !state.guides) { tickCache.clear(); return; }
  state.guides.forEach((guide, gi) => {
    const key = JSON.stringify(guide);
    const cached = tickCache.get(gi);
    if (cached && cached.key === key) return; // already fresh
    invoke("guide_ticks", { index: gi })
      .then((ticks) => {
        tickCache.set(gi, { key, ticks: ticks || [] });
        render();
      })
      .catch((err) => console.error("guide_ticks failed:", err));
  });
  // Drop caches for removed guides.
  for (const gi of [...tickCache.keys()]) {
    if (gi >= state.guides.length) tickCache.delete(gi);
  }
}

function render() {
  resizeCanvas();
  const w = stage.clientWidth, h = stage.clientHeight;
  ctx.clearRect(0, 0, w, h);

  const frames = state ? state.frames || [] : [];

  // Base layer. While previewing, the live camera IS the base — the current
  // frame is deliberately NOT drawn on top of it, because an opaque frame
  // would hide the live view and the onion skins drawn over it. When not
  // previewing, the current frame (timeline view) is the base.
  if (previewOn) {
    if (previewImage) {
      ctx.drawImage(previewImage, 0, 0, w, h);
    } else {
      // First frame can take ~1s while the camera opens; hint the wait.
      ctx.fillStyle = "#8b919c";
      ctx.font = "14px system-ui";
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillText("opening camera\u2026", w / 2, h / 2);
    }
  } else if (state) {
    if (state.cursor >= 0 && state.cursor < frames.length) {
      const entry = getImage(frames[state.cursor]);
      if (entry.loaded) {
        drawImageScaled(entry.img);
      } else {
        drawPlaceholder(); // still loading or failed
      }
    } else {
      drawPlaceholder();
    }
  }

  if (!state) return;

  // Onion skins are drawn ON TOP of the base (live preview or current frame)
  // so they read as translucent ghosts. Previous frames are tinted red, next
  // frames blue; alpha = base_opacity * falloff^|distance|. While previewing
  // the skins anchor to the NEXT capture position (frames.length) — the frame
  // you're about to take — so the most recently captured frames show as
  // ghosts to align against. In the timeline view they anchor to the cursor.
  const onion = state.onion_skin || {};
  if (onion.enabled) {
    const anchor = previewOn ? frames.length : state.cursor;
    const base = onion.base_opacity != null ? onion.base_opacity : 0.5;
    const falloff = onion.falloff != null ? onion.falloff : 0.5;
    const backward = onion.frames_backward || 0;
    const forward = onion.frames_forward || 0;
    for (let d = -backward; d <= forward; d++) {
      if (d === 0) continue;
      const idx = anchor + d;
      if (idx < 0 || idx >= frames.length) continue;
      const alpha = base * Math.pow(falloff, Math.abs(d));
      const tinted = getTinted(frames[idx], d < 0 ? "rgba(255,60,60,0.55)" : "rgba(60,120,255,0.55)");
      if (!tinted) continue; // image still loading; onload triggers a re-render
      ctx.save();
      ctx.globalAlpha = alpha;
      drawImageScaled(tinted);
      ctx.restore();
    }
  }

  drawGuides();
  syncOverlayVideos();
  // Skip tick refresh while dragging: every mousemove would re-stringify
  // guides and re-invoke guide_ticks over IPC, with responses landing out
  // of order. Ticks are refreshed once on mouseup instead.
  if (!drag) refreshGuideTicks();
  syncControls();
}

// ---------------------------------------------------------------------------
// Control syncing (inputs <- state)
// ---------------------------------------------------------------------------

const $ = (id) => document.getElementById(id);

function syncControls() {
  if (!state) return;
  $("proj-name").value = state.name || "";
  $("proj-dir").value = state.project_dir || "";
  $("fps").value = state.fps;

  const onion = state.onion_skin || {};
  $("onion-enabled").checked = !!onion.enabled;
  $("onion-backward").value = onion.frames_backward != null ? onion.frames_backward : 1;
  $("onion-forward").value = onion.frames_forward != null ? onion.frames_forward : 1;
  $("onion-opacity").value = onion.base_opacity != null ? onion.base_opacity : 0.5;
  $("onion-opacity-val").textContent = Number(onion.base_opacity != null ? onion.base_opacity : 0.5).toFixed(2);
  $("onion-falloff").value = onion.falloff != null ? onion.falloff : 0.5;
  $("onion-falloff-val").textContent = Number(onion.falloff != null ? onion.falloff : 0.5).toFixed(2);

  const frames = state.frames || [];
  $("frame-counter").textContent = (frames.length ? state.cursor + 1 : 0) + " / " + frames.length;
  const slider = $("cursor-slider");
  slider.max = Math.max(0, frames.length - 1);
  slider.value = state.cursor;

  renderGuideList();
  renderOverlayList();
}

function renderGuideList() {
  const list = $("guide-list");
  const guides = (state && state.guides) || [];
  // Rebuild only when the list content/selection changed, to avoid clobbering
  // inputs while the user types. Spacing is in the signature so switching to
  // "power" re-renders and reveals the k input.
  const sig = guides.map((g) => g.spacing).join(",") + ":" + guides.length + ":" + selectedGuideIndex;
  if (list.dataset.sig !== sig) {
    list.dataset.sig = sig;
    list.innerHTML = "";
    guides.forEach((g, i) => {
      const item = document.createElement("div");
      item.className = "list-item" + (i === selectedGuideIndex ? " selected" : "");
      const head = document.createElement("div");
      head.className = "item-head";
      head.innerHTML = "<span>Guide " + (i + 1) + "</span>";
      const del = document.createElement("button");
      del.className = "btn-danger";
      del.textContent = "Delete";
      del.addEventListener("click", () => invokeAndSetState("remove_guide", { index: i }));
      head.appendChild(del);
      head.addEventListener("click", (e) => {
        if (e.target === del) return;
        selectedGuideIndex = i;
        render();
      });

      const body = document.createElement("div");
      body.className = "item-body";

      const tickRow = document.createElement("label");
      tickRow.className = "row";
      tickRow.innerHTML = "<span>Tick count</span>";
      const tickInput = document.createElement("input");
      tickInput.type = "number"; tickInput.min = "0"; tickInput.max = "10000"; tickInput.value = g.tick_count != null ? g.tick_count : 0;
      tickInput.addEventListener("change", () => {
        g.tick_count = Math.max(0, parseInt(tickInput.value, 10) || 0);
        persistGuide(i);
      });
      tickRow.appendChild(tickInput);

      const spacingRow = document.createElement("label");
      spacingRow.className = "row";
      spacingRow.innerHTML = "<span>Spacing</span>";
      const spacingSel = document.createElement("select");
      ["linear", "quadratic", "cubic", "power"].forEach((s) => {
        const opt = document.createElement("option");
        opt.value = s; opt.textContent = s;
        spacingSel.appendChild(opt);
      });
      spacingSel.value = spacingKind(g);
      spacingSel.addEventListener("change", () => {
        g.spacing = spacingSel.value === "power" ? { power: spacingK(g) } : spacingSel.value;
        persistGuide(i);
        renderGuideList(); // refresh power-k visibility
      });
      spacingRow.appendChild(spacingSel);

      body.appendChild(tickRow);
      body.appendChild(spacingRow);

      if (spacingKind(g) === "power") {
        const kRow = document.createElement("label");
        kRow.className = "row";
        kRow.innerHTML = "<span>k</span>";
        const kInput = document.createElement("input");
        kInput.type = "number"; kInput.step = "0.1"; kInput.min = "0.1";
        kInput.value = spacingK(g);
        kInput.addEventListener("change", () => {
          g.spacing = { power: parseFloat(kInput.value) || 2 };
          persistGuide(i);
        });
        kRow.appendChild(kInput);
        body.appendChild(kRow);
      }

      item.appendChild(head);
      item.appendChild(body);
      list.appendChild(item);
    });
  }
}

// Guide spacing lives on the wire as a lowercase string ("linear" |
// "quadratic" | "cubic") or, for a custom power curve, as { "power": k }.
function spacingKind(g) {
  const s = g.spacing;
  if (s && typeof s === "object" && typeof s.power === "number") return "power";
  if (typeof s === "string") return s;
  return "linear";
}
function spacingK(g) {
  const s = g.spacing;
  return s && typeof s === "object" && typeof s.power === "number" ? s.power : 2;
}

// Push the edited guide object back to the backend (full replacement).
function persistGuide(i) {
  const guide = state.guides[i];
  invokeAndSetState("update_guide", { index: i, guide: guide });
}

function renderOverlayList() {
  const list = $("overlay-list");
  const overlays = (state && state.overlays) || [];
  const sig = overlays.map((o) => o.path).join("|") + ":" + selectedOverlayIndex;
  if (list.dataset.sig !== sig) {
    list.dataset.sig = sig;
    list.innerHTML = "";
    overlays.forEach((o, i) => {
      const item = document.createElement("div");
      item.className = "list-item" + (i === selectedOverlayIndex ? " selected" : "");
      const head = document.createElement("div");
      head.className = "item-head";
      const name = o.path.split("/").pop() || o.path;
      // textContent, not innerHTML: the overlay path comes from project.json
      // (untrusted) and must not be parsed as HTML.
      const headSpan = document.createElement("span");
      headSpan.textContent = "Overlay " + (i + 1) + ": " + name;
      head.appendChild(headSpan);
      const del = document.createElement("button");
      del.className = "btn-danger";
      del.textContent = "Delete";
      del.addEventListener("click", () => invokeAndSetState("remove_overlay", { index: i }));
      head.appendChild(del);
      head.addEventListener("click", (e) => {
        if (e.target === del) return;
        selectedOverlayIndex = i;
        render();
      });

      const body = document.createElement("div");
      body.className = "item-body";

      // [label, prop, type, attrs]
      const fields = [
        ["opacity", "opacity", "number", { min: 0, max: 1, step: 0.05 }],
        ["x", "x", "number", { step: 0.01 }],
        ["y", "y", "number", { step: 0.01 }],
        ["scale_x", "scale_x", "number", { step: 0.05, min: 0.05 }],
        ["scale_y", "scale_y", "number", { step: 0.05, min: 0.05 }],
        ["rotation_deg", "rotation_deg", "number", { step: 1 }],
        ["start_frame", "start_frame", "number", { step: 1, min: 0 }],
        ["fps_mapping", "fps_mapping", "number", { step: 0.1 }],
      ];
      fields.forEach(([label, prop, type, attrs]) => {
        const row = document.createElement("label");
        row.className = "row";
        row.innerHTML = "<span>" + label + "</span>";
        const input = document.createElement("input");
        input.type = type;
        for (const k in attrs) input[k] = attrs[k];
        input.value = o[prop];
        input.addEventListener("change", () => {
          o[prop] = parseFloat(input.value);
          invokeAndSetState("update_overlay", { index: i, overlay: o });
        });
        row.appendChild(input);
        body.appendChild(row);
      });

      item.appendChild(head);
      item.appendChild(body);
      list.appendChild(item);
    });
  }
}

// ---------------------------------------------------------------------------
// Playback
// ---------------------------------------------------------------------------

function setPlaying(on) {
  playing = on;
  $("btn-play").innerHTML = on ? "&#x275A;&#x275A;" : "&#x25B6;";
  if (playTimer) { clearInterval(playTimer); playTimer = null; }
  if (on) {
    // Advance at the project fps, looping forever. The cursor advances
    // LOCALLY (no backend round-trip per frame) and is persisted once on
    // stop, so playback doesn't spam the event log or rewrite project.json.
    const fps = (state && state.fps) || 12;
    playTimer = setInterval(() => {
      if (!state || !state.frames || state.frames.length === 0) return;
      state.cursor = (state.cursor + 1) % state.frames.length;
      render();
    }, 1000 / fps);
  } else if (state && state.frames && state.frames.length > 0) {
    invokeAndSetState("set_cursor", { index: state.cursor });
  }
}

// ---------------------------------------------------------------------------
// Camera preview: self-paced loop
// ---------------------------------------------------------------------------

// Safety floor: a pathological instant-return (e.g. a stale buffer) must not
// spin the CPU/IPC. Normally the backend frame() blocks ~33ms, so this never
// triggers.
const PREVIEW_MIN_FRAME_MS = 16;

function setPreview(on) {
  previewGen++; // invalidate any in-flight responses / loop iterations
  previewOn = on;
  if (on) {
    const gen = previewGen;
    // Self-paced loop: after each frame is drawn, immediately request the
    // next one. The backend's blocking frame() call paces the loop at the
    // camera's native rate, so the preview is NOT tied to a timer or the
    // project fps.
    (async () => {
      while (previewOn && gen === previewGen) {
        const startedAt = performance.now();
        try {
          const camera = $("cameras").selectedIndex;
          const b64 = await invoke("preview_frame", { camera: camera >= 0 ? camera : 0 });
          if (gen !== previewGen) return; // toggled off while capturing
          const img = new Image();
          await new Promise((resolve) => {
            img.onload = resolve;
            img.onerror = resolve;
            img.src = "data:image/jpeg;base64," + b64;
          });
          if (gen !== previewGen) return; // toggled off while decoding
          previewImage = img;
          render();
        } catch (err) {
          console.error("preview_frame failed:", err);
          await new Promise((resolve) => setTimeout(resolve, 250));
          continue; // back off and keep the loop alive
        }
        // Safety floor: if the frame came back suspiciously fast, sleep the
        // remainder so we can't spin.
        const elapsed = performance.now() - startedAt;
        if (elapsed < PREVIEW_MIN_FRAME_MS) {
          await new Promise((resolve) => setTimeout(resolve, PREVIEW_MIN_FRAME_MS - elapsed));
        }
      }
    })();
    render(); // draw the "opening camera" hint while the first frame is in flight
  } else {
    previewImage = null;
    // Let the backend release the camera so the indicator light goes off.
    invoke("release_camera", {}).catch(() => {});
    render();
  }
}

// Turn the camera light off when the window/tab closes. Backend release is
// idempotent, so releasing when the camera was never opened (or already
// released on toggle-off) is a safe no-op.
window.addEventListener("pagehide", () => { invoke("release_camera", {}).catch(() => {}); });

// ---------------------------------------------------------------------------
// Events polling (debug panel)
// ---------------------------------------------------------------------------

function fetchEvents() {
  invoke("get_events", { tail: 50 })
    .then((events) => {
      const list = events || [];
      $("events").textContent = list
        .map((e) => (typeof e === "string" ? e : JSON.stringify(e)))
        .join("\n");
    })
    .catch(() => { /* backend may not be ready */ });
}

function startEventsPolling() {
  if (eventsTimer) return;
  fetchEvents();
  eventsTimer = setInterval(fetchEvents, 2000);
}

function stopEventsPolling() {
  if (eventsTimer) { clearInterval(eventsTimer); eventsTimer = null; }
}

// Only poll while the Events panel is open; fetch immediately on open.
const eventsPanel = $("events-panel");
eventsPanel.addEventListener("toggle", () => {
  if (eventsPanel.open) startEventsPolling();
  else stopEventsPolling();
});

// ---------------------------------------------------------------------------
// Canvas mouse interaction: guide handle dragging + overlay dragging
// ---------------------------------------------------------------------------

const HANDLE_RADIUS = 10; // px hit area for guide handles

function canvasMousePos(e) {
  const rect = canvas.getBoundingClientRect();
  return [e.clientX - rect.left, e.clientY - rect.top];
}

// Find a guide handle near (mx,my) in canvas px. Prefer the selected guide.
function hitTestHandle(mx, my) {
  if (!state || !state.guides) return null;
  const w = stage.clientWidth, h = stage.clientHeight;
  const order = [];
  if (selectedGuideIndex >= 0 && selectedGuideIndex < state.guides.length) {
    order.push(selectedGuideIndex);
  }
  state.guides.forEach((_, i) => { if (i !== selectedGuideIndex) order.push(i); });
  for (const gi of order) {
    const g = state.guides[gi];
    const names = ["p0", "c0", "c1", "p1"];
    for (const name of names) {
      const hx = g[name][0] * w, hy = g[name][1] * h;
      if (Math.hypot(mx - hx, my - hy) <= HANDLE_RADIUS) {
        return { guide: gi, handle: name };
      }
    }
  }
  return null;
}

let drag = null; // { kind: "handle", guide, handle } | { kind: "overlay", index }

canvas.addEventListener("mousedown", (e) => {
  if (!state) return;
  const [mx, my] = canvasMousePos(e);
  const hit = hitTestHandle(mx, my);
  if (hit) {
    selectedGuideIndex = hit.guide;
    drag = { kind: "handle", guide: hit.guide, handle: hit.handle, moved: false };
    render();
    return;
  }
  // Otherwise, if an overlay is selected, drag it. Plain drag moves x/y;
  // Alt-drag scales x only.
  if (selectedOverlayIndex >= 0 && selectedOverlayIndex < state.overlays.length) {
    drag = { kind: "overlay", index: selectedOverlayIndex, moved: false, lastX: mx, lastY: my };
  }
});

window.addEventListener("mousemove", (e) => {
  if (!drag || !state) return;
  const [mx, my] = canvasMousePos(e);
  const w = stage.clientWidth, h = stage.clientHeight;
  if (drag.kind === "handle") {
    const g = state.guides[drag.guide][drag.handle];
    g[0] = Math.min(1, Math.max(0, mx / w));
    g[1] = Math.min(1, Math.max(0, my / h));
    drag.moved = true;
    render();
  } else if (drag.kind === "overlay") {
    const o = state.overlays[drag.index];
    const dx = (mx - drag.lastX) / w;
    const dy = (my - drag.lastY) / h;
    if (e.altKey) {
      // Alt: scale x only, proportional to horizontal drag distance.
      o.scale_x = Math.max(0.05, (o.scale_x || 1) + dx * 2);
    } else {
      o.x = Math.min(1, Math.max(0, (o.x || 0) + dx));
      o.y = Math.min(1, Math.max(0, (o.y || 0) + dy));
    }
    drag.lastX = mx;
    drag.lastY = my;
    drag.moved = true;
    render();
  }
});

window.addEventListener("mouseup", () => {
  if (!drag) return;
  const d = drag;
  drag = null;
  if (!d.moved) return;
  // Ticks were skipped during the drag; refresh once now.
  refreshGuideTicks();
  if (d.kind === "handle") {
    persistGuide(d.guide);
  } else if (d.kind === "overlay") {
    invokeAndSetState("update_overlay", { index: d.index, overlay: state.overlays[d.index] });
  }
});

// ---------------------------------------------------------------------------
// Keyboard shortcuts (ignored while typing in form controls)
// ---------------------------------------------------------------------------

function isTypingTarget(el) {
  if (!el) return false;
  const tag = el.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || el.isContentEditable;
}

window.addEventListener("keydown", (e) => {
  if (isTypingTarget(e.target) || !state) return;
  const frames = state.frames || [];
  switch (e.key) {
    case " ":
      e.preventDefault(); // don't re-trigger the focused button
      captureFrame();
      break;
    case "ArrowLeft":
      e.preventDefault();
      invokeAndSetState("step_frame", { delta: -1 });
      break;
    case "ArrowRight":
      e.preventDefault();
      invokeAndSetState("step_frame", { delta: 1 });
      break;
    case "Home":
      e.preventDefault();
      invokeAndSetState("set_cursor", { index: 0 });
      break;
    case "End":
      e.preventDefault();
      invokeAndSetState("set_cursor", { index: Math.max(0, frames.length - 1) });
      break;
  }
});

// ---------------------------------------------------------------------------
// Toolbar wiring
// ---------------------------------------------------------------------------

$("btn-new").addEventListener("click", () => {
  const name = $("proj-name").value.trim() || "Untitled";
  const dir = $("proj-dir").value.trim();
  const fps = parseInt($("fps").value, 10) || 12;
  invokeAndSetState("new_project", { name, dir: dir || null, fps });
});

$("btn-open").addEventListener("click", () => {
  const dir = $("proj-dir").value.trim();
  if (!dir) { alert("Enter a project directory to open."); return; }
  invokeAndSetState("open_project", { dir });
});

$("btn-save").addEventListener("click", () => {
  // If a capture-session is active, Save runs the "save as project" flow
  // rather than the plain in-place save.
  if (sessionActive) { saveSessionAsProject(); return; }
  invokeAndSetState("save_project", {});
});

$("fps").addEventListener("change", () => {
  const fps = Math.max(1, parseInt($("fps").value, 10) || 12);
  invokeAndSetState("set_fps", { fps });
});

async function refreshCameras() {
  const sel = $("cameras");
  const prev = sel.value;
  sel.innerHTML = "";
  try {
    const cameras = await invoke("list_cameras", {});
    (cameras || []).forEach((c) => {
      const opt = document.createElement("option");
      opt.value = c.index;
      opt.textContent = c.name;
      sel.appendChild(opt);
    });
    if (prev !== null && [...sel.options].some((o) => o.value === prev)) sel.value = prev;
  } catch (err) {
    console.error("list_cameras failed:", err);
  }
}

$("btn-cam-refresh").addEventListener("click", refreshCameras);

$("cameras").addEventListener("change", () => {
  const index = parseInt($("cameras").value, 10);
  if (!Number.isNaN(index)) {
    // Camera selection is UI-side state; works with no project open.
    invoke("select_camera", { index }).catch((err) => console.error("select_camera failed:", err));
  }
});

$("preview-toggle").addEventListener("change", (e) => setPreview(e.target.checked));

$("btn-capture").addEventListener("click", () => captureFrame());

// ---------------------------------------------------------------------------
// Onion skin wiring
// ---------------------------------------------------------------------------

function onionConfig() {
  return {
    enabled: $("onion-enabled").checked,
    frames_backward: Math.max(0, parseInt($("onion-backward").value, 10) || 0),
    frames_forward: Math.max(0, parseInt($("onion-forward").value, 10) || 0),
    base_opacity: parseFloat($("onion-opacity").value),
    falloff: parseFloat($("onion-falloff").value),
  };
}

// Debounce slider drags so we don't spam the backend on every input event.
let onionTimer = null;
function pushOnionSkin() {
  if (onionTimer) clearTimeout(onionTimer);
  onionTimer = setTimeout(() => invokeAndSetState("set_onion_skin", { config: onionConfig() }), 200);
  // Show slider values immediately.
  $("onion-opacity-val").textContent = parseFloat($("onion-opacity").value).toFixed(2);
  $("onion-falloff-val").textContent = parseFloat($("onion-falloff").value).toFixed(2);
}
["onion-enabled", "onion-backward", "onion-forward", "onion-opacity", "onion-falloff"].forEach((id) => {
  $(id).addEventListener("input", pushOnionSkin);
  $(id).addEventListener("change", pushOnionSkin);
});

// ---------------------------------------------------------------------------
// Frames wiring (import / delete)
// ---------------------------------------------------------------------------

$("btn-import-frames").addEventListener("click", () => {
  if (!state) return;
  // Accept newline- or comma-separated image paths.
  const paths = $("import-paths").value
    .split(/[\n,]+/)
    .map((s) => s.trim())
    .filter(Boolean);
  if (paths.length === 0) return;
  $("import-status").textContent = "Importing...";
  invokeAndSetState("import_frames", { paths })
    .then(() => { $("import-status").textContent = "Imported " + paths.length + " frame(s)"; })
    .catch((err) => {
      console.error("import_frames failed:", err);
      $("import-status").textContent = "Import failed: " + err;
    });
});

$("btn-delete-frame").addEventListener("click", () => {
  if (!state || !state.frames || state.frames.length === 0) return;
  const removedPath = state.frames[state.cursor];
  invokeAndSetState("remove_frame", { index: state.cursor }).then((after) => {
    // Drop cache entries for the removed frame if it is really gone.
    if (after && after.frames && after.frames.indexOf(removedPath) !== -1) return;
    imageCache.delete(removedPath);
    for (const key of [...tintCache.keys()]) {
      if (key.startsWith(removedPath + "|")) tintCache.delete(key);
    }
  }).catch((err) => console.error("remove_frame failed:", err));
});

// ---------------------------------------------------------------------------
// Guides wiring
// ---------------------------------------------------------------------------

$("btn-add-guide").addEventListener("click", () => {
  const guide = {
    p0: [0.25, 0.5],
    c0: [0.4, 0.3],
    c1: [0.6, 0.7],
    p1: [0.75, 0.5],
    spacing: "linear",
    tick_count: 8,
  };
  invokeAndSetState("add_guide", { guide }).then(() => {
    if (state && state.guides) {
      selectedGuideIndex = state.guides.length - 1;
      render();
    }
  });
});

// ---------------------------------------------------------------------------
// Overlays wiring
// ---------------------------------------------------------------------------

function defaultOverlay(path) {
  return {
    path,
    x: 0.5,
    y: 0.5,
    scale_x: 1,
    scale_y: 1,
    rotation_deg: 0,
    opacity: 1,
    start_frame: 0,
    fps_mapping: 1,
  };
}

$("btn-add-overlay").addEventListener("click", () => {
  const path = $("overlay-path").value.trim();
  if (!path) { alert("Enter a video file path."); return; }
  invokeAndSetState("add_overlay", { overlay: defaultOverlay(path) });
});

$("btn-download-youtube").addEventListener("click", async () => {
  const url = $("youtube-url").value.trim();
  if (!url) { alert("Enter a YouTube URL."); return; }
  try {
    const path = await invoke("download_youtube", { url });
    await invokeAndSetState("add_overlay", { overlay: defaultOverlay(path) });
  } catch (err) {
    console.error("download_youtube failed:", err);
    alert("download_youtube failed: " + err);
  }
});

// ---------------------------------------------------------------------------
// Export wiring
// ---------------------------------------------------------------------------

$("btn-export").addEventListener("click", async () => {
  if (!state) return;
  const format = $("export-format").value;
  const startRaw = $("export-start").value.trim();
  const endRaw = $("export-end").value.trim();
  // Blank range endpoints mean "to the ends of the frame list".
  const range = (startRaw === "" && endRaw === "")
    ? null
    : {
        start: startRaw === "" ? 0 : parseInt(startRaw, 10),
        end: endRaw === "" ? (state.frames.length - 1) : parseInt(endRaw, 10),
      };
  $("export-output").textContent = "Exporting...";
  try {
    const result = await invoke("export", {
      format,
      range,
      fps: state.fps,
      outDir: state.project_dir,
    });
    $("export-output").textContent =
      (result && result.output ? result.output : "(no output path)") +
      (result && result.frames_written != null ? "  (" + result.frames_written + " frames)" : "");
  } catch (err) {
    console.error("export failed:", err);
    $("export-output").textContent = "Export failed: " + err;
  }
});

// ---------------------------------------------------------------------------
// Timeline wiring
// ---------------------------------------------------------------------------

$("btn-prev").addEventListener("click", () => invokeAndSetState("step_frame", { delta: -1 }));
$("btn-next").addEventListener("click", () => invokeAndSetState("step_frame", { delta: 1 }));
$("btn-play").addEventListener("click", () => setPlaying(!playing));

// Debounce set_cursor during slider drags: each backend mutate appends an
// event, rewrites project.json, and clones the project twice over IPC.
let cursorTimer = null;
$("cursor-slider").addEventListener("input", (e) => {
  const index = parseInt(e.target.value, 10);
  if (state && !Number.isNaN(index)) {
    // Optimistic local move; persist after a short idle period.
    state.cursor = index;
    render();
    if (cursorTimer) clearTimeout(cursorTimer);
    cursorTimer = setTimeout(() => {
      cursorTimer = null;
      invokeAndSetState("set_cursor", { index });
    }, 150);
  }
});
$("cursor-slider").addEventListener("change", (e) => {
  // Drag end (or keyboard step): flush any pending persist immediately.
  const index = parseInt(e.target.value, 10);
  if (state && !Number.isNaN(index)) {
    if (cursorTimer) { clearTimeout(cursorTimer); cursorTimer = null; }
    state.cursor = index;
    invokeAndSetState("set_cursor", { index });
  }
});

// ---------------------------------------------------------------------------
// Capture session (unsaved frames captured before a project exists)
// ---------------------------------------------------------------------------

// True while the backend reports an unsaved capture-session is active.
let sessionActive = false;

// Capture a frame, then refresh the session banner (capture_frame now
// auto-creates a session when no project is open and still returns a Project).
async function captureFrame() {
  await invokeAndSetState("capture_frame", {});
  await refreshSessionBanner();
}

// Query session_state and show/hide the banner accordingly. session_state is
// NOT a Project, so it uses a plain invoke (not invokeAndSetState).
async function refreshSessionBanner() {
  const banner = $("session-banner");
  try {
    const session = await invoke("session_state", {});
    if (session) {
      sessionActive = true;
      $("session-banner-text").textContent =
        "\u25cf Session \u2014 " + session.frames + " frames (unsaved)";
      banner.hidden = false;
    } else {
      sessionActive = false;
      banner.hidden = true;
    }
  } catch (err) {
    console.error("session_state failed:", err);
    sessionActive = false;
    banner.hidden = true;
  }
}

// Save the active capture-session as a project. Prefer the native folder
// picker; fall back to a prompt when it returns null (cancelled/unavailable).
async function saveSessionAsProject() {
  const name = $("proj-name").value.trim() || "Untitled";
  const fps = parseInt($("fps").value, 10) || 12;
  let dir = null;
  try {
    dir = await invoke("pick_folder", {});
  } catch (err) {
    console.error("pick_folder failed:", err);
    dir = null;
  }
  if (!dir) {
    dir = prompt("Project directory:", "");
  }
  if (!dir) return; // user cancelled both the picker and the prompt
  await invokeAndSetState("save_session_as_project", { name, dir, fps });
  await refreshSessionBanner();
}

$("btn-session-save").addEventListener("click", () => saveSessionAsProject());

$("btn-session-discard").addEventListener("click", async () => {
  if (!confirm("Discard the unsaved capture session? This cannot be undone.")) return;
  try {
    await invoke("discard_session", {});
  } catch (err) {
    console.error("discard_session failed:", err);
    return;
  }
  state = null;
  render();
  await refreshSessionBanner();
});

// ---------------------------------------------------------------------------
// Boot
// ---------------------------------------------------------------------------

window.addEventListener("resize", render);
new ResizeObserver(render).observe(stage);

async function boot() {
  refreshCameras();
  // Events polling is driven by the Events panel's toggle event.
  // Try to resume the last project; a fresh app may have none.
  try {
    state = await invoke("get_state", {});
  } catch (err) {
    console.log("No project state yet:", err);
    state = null;
  }
  render();
  await refreshSessionBanner();
}

boot();