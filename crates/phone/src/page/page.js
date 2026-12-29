// The phone as a camera. Draws the video on a canvas and sends it as JPEGs over WebRTC data
// channels, so that the app gets exactly the pictures that it shows and takes.
'use strict';

const $ = id => document.getElementById(id);
const video = $('video');
const nap = ms => new Promise(done => setTimeout(done, ms));
const quarter = angle => ((Math.round(angle / 90) * 90) % 360 + 360) % 360;

// ---- What is remembered

// Some browsers throw when the user does not allow storage. Then it lasts as long as the page.
function memory(kind) {
  const spare = {};
  return {
    get(key) {
      try { return JSON.parse(window[kind].getItem(key)); } catch { return spare[key] ?? null; }
    },
    set(key, value) {
      spare[key] = value;
      try { window[kind].setItem(key, JSON.stringify(value)); } catch { /* spare */ }
    },
  };
}
const forever = memory('localStorage');
const thisTab = memory('sessionStorage');

function randomId() {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), b => b.toString(16).padStart(2, '0')).join('');
}
const phoneId = forever.get('id') || randomId();
forever.set('id', phoneId);
const pageId = randomId();

// ---- The camera

const SIZES = [
  { width: { ideal: 3840 }, height: { ideal: 2160 } },
  { width: { ideal: 1920 }, height: { ideal: 1080 } },
  {},
];
const RATE = { frameRate: { ideal: 30 } };

let started = false;
let track = null;
let can = {}; // what the track is able to do
let size = SIZES[0];
let cameraBusy = null; // a promise while the camera is being opened
let problem = null; // 'denied', 'busy', 'missing' or 'stopped'
let resting = false; // off because nobody needs it
let lastFrame = 0;
let lastOpened = 0;
let lens = forever.get('lens'); // { id, label, facing } or null for the usual one
let zoom = forever.get('zoom');
let held = thisTab.get('held'); // the values that are held, or null
let light = false;

function openCamera() {
  cameraBusy ||= (async () => {
    closeCamera();
    problem = null;
    resting = false;
    lastOpened = performance.now();
    show();
    try {
      await reallyOpen();
    } catch (error) {
      problem = reason(error);
      closeCamera();
    }
  })().finally(() => { cameraBusy = null; show(); });
  return cameraBusy;
}

async function reallyOpen() {
  let stream = await findCamera();
  let lenses = await listLenses();
  // Some browsers give the cameras new ids each time, but not new names.
  const same = lens && lenses.find(l => l.label && l.label === lens.label);
  if (same && same.id !== lens.id && stream.getVideoTracks()[0].label !== lens.label) {
    lens = same;
    stream.getTracks().forEach(t => t.stop());
    stream = await findCamera();
    lenses = await listLenses();
  }
  track = stream.getVideoTracks()[0];
  can = track.getCapabilities ? track.getCapabilities() : {};
  const mine = track;
  track.onended = () => { if (track === mine) { closeCamera(); problem = 'stopped'; show(); } };
  track.onmute = track.onunmute = () => show();
  video.srcObject = stream;
  await video.play().catch(() => {});
  lastFrame = performance.now();
  light = false;
  showLenses(lenses);
  showSettings();
  await applySettings();
}

async function findCamera() {
  const usual = { facingMode: { ideal: lens?.facing || 'environment' } };
  const who = lens?.id ? [{ deviceId: { exact: lens.id } }, usual] : [usual];
  // Chrome on Android tells about the zoom only if asked for it.
  const extra = /Android/.test(navigator.userAgent) ? { zoom: true } : {};
  let last;
  for (const which of who) {
    for (size of SIZES) {
      try {
        return await navigator.mediaDevices.getUserMedia({
          audio: false, video: { ...which, ...size, ...RATE, ...extra },
        });
      } catch (error) {
        last = error;
        if (error.name === 'NotAllowedError' || error.name === 'SecurityError') throw error;
        if (which.deviceId && error.name !== 'NotReadableError') break;
      }
    }
  }
  throw last;
}

function closeCamera() {
  const old = track;
  track = null;
  can = {};
  if (old) {
    old.onended = old.onmute = old.onunmute = null;
    old.stop();
  }
  video.srcObject = null;
}

function reason(error) {
  switch (error.name) {
    case 'NotAllowedError': case 'SecurityError': return 'denied';
    case 'NotReadableError': case 'AbortError': return 'busy';
    case 'NotFoundError': case 'OverconstrainedError': return 'missing';
    default: return 'stopped';
  }
}

async function listLenses() {
  const devices = (await navigator.mediaDevices.enumerateDevices()).filter(d => d.kind === 'videoinput');
  const lenses = devices.map(d => {
    const facing = d.getCapabilities?.().facingMode?.[0]
      || (/back|rear|rück|arri|traser|traseir|poster|achter|后|後|背/i.test(d.label) ? 'environment'
        : /front|user|vorder|avant|frontal|anter|voor|前/i.test(d.label) ? 'user' : '');
    return { id: d.deviceId, label: d.label, facing };
  });
  const order = l => ['environment', '', 'user'].indexOf(l.facing);
  lenses.sort((a, b) => order(a) - order(b));
  const used = {};
  for (const l of lenses) {
    // Android calls them such as "camera2 0, facing back".
    const technical = !l.label || /^camera\d? /i.test(l.label);
    const name = !technical ? l.label
      : l.facing === 'environment' ? 'Back camera' : l.facing === 'user' ? 'Front camera' : 'Camera';
    used[name] = (used[name] || 0) + 1;
    l.name = used[name] > 1 ? `${name} ${used[name]}` : name;
  }
  return lenses.filter(l => l.id);
}

let lenses = [];
function showLenses(list) {
  lenses = list;
  const now = track.getSettings().deviceId;
  $('lens').replaceChildren(...list.map(l => new Option(l.name, l.id, false, l.id === now)));
  $('lens-row').hidden = list.length < 2;
}
$('lens').onchange = () => {
  const { id, label, facing } = lenses.find(l => l.id === $('lens').value);
  lens = { id, label, facing };
  forever.set('lens', lens);
  // Another camera is another picture: what was set for the last one is of no use.
  zoom = held = null;
  forever.set('zoom', null);
  thisTab.set('held', null);
  setFixed(null);
  openCamera();
};

// Things that can be held, with the values to hold them at.
const HOLDS = [
  ['focus', 'focusMode', ['focusDistance']],
  ['exposure', 'exposureMode', ['exposureTime', 'iso']],
  ['colour', 'whiteBalanceMode', ['colorTemperature']],
];
const canHold = () => HOLDS.filter(([, mode]) => can[mode]?.includes?.('manual') && can[mode].length > 1);

function showSettings() {
  const range = can.zoom;
  $('zoom-row').hidden = !(range && range.max > range.min);
  if (range) {
    const now = zoom ?? track.getSettings().zoom ?? range.min;
    Object.assign($('zoom'), { min: range.min, max: range.max, step: range.step || 0.1 });
    $('zoom').value = now;
    $('zoom-value').value = `${Number(now).toFixed(1)}×`;
  }
  const names = canHold().map(([name]) => name);
  $('hold-row').hidden = !names.length;
  $('hold-label').textContent = `Hold ${names.join(', ').replace(/, (?=[^,]*$)/, ' and ')}`;
  $('hold').checked = !!held;
  $('light-row').hidden = !can.torch;
  $('light').checked = light;
}

let applying = Promise.resolve();
let applyAgain = false;
function applySettings() {
  // While the slider moves, only the last position matters.
  if (applyAgain) return applying;
  applyAgain = true;
  applying = applying.then(async () => {
    applyAgain = false;
    const mine = track;
    if (!mine?.applyConstraints) return;
    // Each call replaces what the last one asked for, so this is always everything.
    const advanced = [];
    if (can.zoom && zoom !== null) advanced.push({ zoom });
    for (const [, mode, values] of canHold()) {
      const one = { [mode]: held ? 'manual' : can[mode].find(m => m !== 'manual') };
      if (held) for (const v of values) if (can[v] && held[v] != null) one[v] = held[v];
      if (held || holding) advanced.push(one);
    }
    if (can.torch) advanced.push({ torch: light });
    if (!advanced.length) return;
    const before = mine.getSettings();
    await mine.applyConstraints({ advanced });
    const after = mine.getSettings();
    if (after.width !== before.width || after.height !== before.height) {
      await mine.applyConstraints({ ...size, ...RATE, advanced });
    }
    holding = !!held;
  }).catch(() => {});
  return applying;
}
let holding = false;

$('zoom').oninput = () => {
  zoom = Number($('zoom').value);
  forever.set('zoom', zoom);
  $('zoom-value').value = `${zoom.toFixed(1)}×`;
  applySettings();
};
$('hold').onchange = () => {
  held = null;
  if ($('hold').checked) {
    const now = track?.getSettings() || {};
    held = {};
    for (const [, , values] of canHold()) for (const v of values) held[v] = now[v] ?? null;
  }
  thisTab.set('held', held);
  applySettings();
};
$('light').onchange = () => { light = $('light').checked; applySettings(); };

// ---- Which way up

// Browsers turn the video when the screen turns. That is right until the first picture was taken.
// After that it must stay as it was: a phone that looks straight down turns its screen for no
// reason, and one picture lying on its side would spoil the animation.
let turn = forever.get('turn') || 0; // by the user, clockwise
let fixed = thisTab.get('fixed'); // { angle, wide, width, height } since the first picture

const screenAngle = () => quarter(window.orientation ?? screen.orientation?.angle ?? 0);

function setFixed(value) {
  fixed = value;
  thisTab.set('fixed', value);
  show();
}

// How far the video has to be turned, clockwise.
function toTurn() {
  let angle = turn;
  if (fixed && video.videoWidth) {
    const by = quarter(screenAngle() - fixed.angle);
    const swapped = (video.videoWidth > video.videoHeight) !== fixed.wide;
    // Some browsers do not turn the video, which shows by its shape.
    if (by === 180 || (by && swapped)) {
      angle += track?.getSettings().facingMode === 'user' ? -by : by;
    }
  }
  return quarter(angle);
}

const wasTurned = () => !!fixed && toTurn() !== turn;

// The size of the pictures that the app gets.
function pictureSize() {
  if (fixed) return [fixed.width, fixed.height];
  const [w, h] = [video.videoWidth, video.videoHeight];
  return toTurn() % 180 ? [h, w] : [w, h];
}

function draw(canvas, width, height) {
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
  }
  const pen = canvas.getContext('2d', { alpha: false });
  const angle = toTurn();
  const [w, h] = [video.videoWidth, video.videoHeight];
  const [across, down] = angle % 180 ? [h, w] : [w, h];
  const scale = Math.min(width / across, height / down);
  pen.imageSmoothingQuality = 'high';
  pen.setTransform(1, 0, 0, 1, 0, 0);
  if (Math.abs(across * scale - width) > 1 || Math.abs(down * scale - height) > 1) {
    pen.fillRect(0, 0, width, height);
  }
  if (!angle && scale === 1) {
    pen.drawImage(video, 0, 0);
    return;
  }
  // Up to the edges, if it is only the rounding that differs.
  const fit = (full, part) => (Math.abs(full - part) <= 1 ? full : part);
  const [a, d] = [fit(width, across * scale), fit(height, down * scale)];
  const [dw, dh] = angle % 180 ? [d, a] : [a, d];
  pen.translate(width / 2, height / 2);
  pen.rotate(angle * Math.PI / 180);
  pen.drawImage(video, -dw / 2, -dh / 2, dw, dh);
}

function toJpeg(canvas, quality) {
  return new Promise((done, fail) => {
    canvas.toBlob(blob => (blob ? blob.arrayBuffer().then(done, fail) : fail(new Error('no picture'))),
      'image/jpeg', quality);
  });
}

$('turn').onclick = () => {
  turn = quarter(turn + 90);
  forever.set('turn', turn);
  setFixed(null);
};
$('turned-button').onclick = () => setFixed(null);

// ---- Sending

const PIECE = 16 * 1024;
let link = null; // { pc, control, live, still, heard, ... } when connected
let watched = false;

function sendPieces(channel, number, bytes, from, to) {
  const count = Math.ceil(bytes.byteLength / PIECE);
  for (let i = from; i < Math.min(to, count); i++) {
    const data = new Uint8Array(bytes, i * PIECE, Math.min(PIECE, bytes.byteLength - i * PIECE));
    const piece = new Uint8Array(8 + data.length);
    const head = new DataView(piece.buffer);
    head.setUint32(0, number);
    head.setUint16(4, i);
    head.setUint16(6, count);
    piece.set(data, 8);
    channel.send(piece);
  }
  return count;
}

// The live view, best first.
const LEVELS = [
  { side: 1280, quality: 0.75, rate: 30 },
  { side: 1280, quality: 0.6, rate: 30 },
  { side: 1280, quality: 0.5, rate: 20 },
  { side: 960, quality: 0.55, rate: 20 },
  { side: 960, quality: 0.45, rate: 15 },
  { side: 640, quality: 0.45, rate: 15 },
];
// Pictures on their way at the same time. More would only be more delay.
const ON_THEIR_WAY = 3;

const live = {
  canvas: document.createElement('canvas'),
  level: 1,
  number: 0,
  arrived: 0,
  encoding: false,
  last: 0,
  sent: new Map(),
  // Since the last look at how it goes:
  delays: [],
  skipped: 0,
  made: 0,
  looked: 0,
  goodFor: 0,
  climb: 3, // seconds that it has to go well before trying better pictures
  climbed: -1e9, // when this was last tried

  reset() {
    Object.assign(this, { number: 0, arrived: 0, delays: [], skipped: 0, made: 0, looked: performance.now(), goodFor: 0 });
    this.sent.clear();
  },

  // A new frame is there. Sends it unless this would only make a queue.
  async frame() {
    const now = performance.now();
    const { side, quality, rate } = LEVELS[this.level];
    if (!link || !watched || this.encoding || stills.sending || document.hidden) return;
    if (now - this.last < 1000 / rate - 6) return;
    const waiting = this.number - this.arrived;
    if (link.live.bufferedAmount > 0 || (waiting >= ON_THEIR_WAY && now - this.last < 500)) {
      this.skipped++;
      return;
    }
    const mine = link;
    this.last = now;
    this.encoding = true;
    try {
      const [w, h] = pictureSize();
      const scale = Math.min(1, side / Math.max(w, h));
      draw(this.canvas, Math.round(w * scale), Math.round(h * scale));
      const jpeg = await toJpeg(this.canvas, quality);
      if (link !== mine || !watched) return;
      this.number++;
      this.made++;
      this.sent.set(this.number, now);
      sendPieces(mine.live, this.number, jpeg, 0, Infinity);
    } catch { /* The next frame is not far. */ } finally {
      this.encoding = false;
    }
  },

  got(number) {
    const at = this.sent.get(number);
    if (at !== undefined) this.delays.push(performance.now() - at);
    this.arrived = Math.max(this.arrived, number);
    for (const n of this.sent.keys()) if (n <= number) this.sent.delete(n);
  },

  // Once a second: better or worse pictures?
  look() {
    const now = performance.now();
    const seconds = (now - this.looked) / 1000;
    const { delays, skipped, made } = this;
    Object.assign(this, { looked: now, delays: [], skipped: 0, made: 0 });
    if (!link || !watched || stills.sending || document.hidden || seconds > 3 || !made) return;
    delays.sort((a, b) => a - b);
    const delay = delays.length ? delays[delays.length >> 1] : 1000;
    const { rate } = LEVELS[this.level];
    this.delay = delay;
    this.rate = made / seconds;
    if (delay > 200 || skipped > made / 3 || this.rate < Math.min(rate, 12) * 0.6) {
      // Only if better pictures were just tried in vain: not so soon the next time.
      this.climb = now - this.climbed < 10000 ? Math.min(this.climb * 2, 60) : 3;
      this.goodFor = 0;
      this.level = Math.min(this.level + 1, LEVELS.length - 1);
    } else if (delay < 120 && skipped <= made / 10 && ++this.goodFor >= this.climb && this.level > 0) {
      this.goodFor = 0;
      this.level--;
      this.climbed = now;
    } else if (now - this.climbed > 10000 && this.goodFor > 10) {
      this.climb = Math.min(this.climb, 10);
    }
  },
};

// Stills: whole frames of the same video, so that they show exactly what the live view shows.
const stills = {
  canvas: document.createElement('canvas'),
  grabbing: Promise.resolve(),
  delivering: Promise.resolve(),
  sending: 0,

  take(number) {
    const mine = link;
    this.sending++;
    const asked = performance.now();
    this.grabbing = this.grabbing.then(() => this.grab(asked)).catch(() => null);
    const jpeg = this.grabbing;
    // One after the other, so that they arrive in order.
    this.delivering = this.delivering.then(async () => {
      const bytes = await jpeg;
      if (link !== mine) return;
      if (bytes) await this.deliver(mine, number, bytes);
      else mine.still.send(JSON.stringify({ t: 'nostill', n: number, camera: cameraState() }));
    }).catch(() => {}).finally(() => { this.sending--; });
  },

  async grab(asked) {
    if (document.hidden) throw new Error('hidden');
    if (!track) await openCamera();
    await freshFrame(asked);
    const [w, h] = pictureSize();
    draw(this.canvas, w, h);
    if (!fixed) setFixed({ angle: screenAngle(), wide: video.videoWidth > video.videoHeight, width: w, height: h });
    return toJpeg(this.canvas, 0.95);
  },

  async deliver(mine, number, bytes) {
    const channel = mine.still;
    const pieces = Math.ceil(bytes.byteLength / PIECE);
    for (let i = 0; i < pieces; i += 16) {
      while (channel.bufferedAmount > 1024 * 1024) {
        if (link !== mine) return;
        await Promise.race([new Promise(low => { channel.onbufferedamountlow = low; }), nap(200)]);
      }
      sendPieces(channel, number, bytes, i, i + 16);
    }
    while (channel.bufferedAmount > 0 && link === mine) await nap(10);
  },
};

// Every new frame of the video ends up here.
let waiters = [];
function onFrame(now, info) {
  lastFrame = performance.now();
  waiters = waiters.filter(waiter => !waiter(info));
  live.frame();
  nextFrame();
}
function nextFrame() {
  if (video.requestVideoFrameCallback) {
    video.requestVideoFrameCallback(onFrame);
    return;
  }
  const before = video.currentTime;
  const look = now => (video.currentTime !== before ? onFrame(now, {}) : requestAnimationFrame(look));
  requestAnimationFrame(look);
}

// Waits for a frame that the camera has made after `asked`. If the browser does not say when it
// made them, the first few may be from before.
function freshFrame(asked) {
  return new Promise((done, fail) => {
    let seen = 0;
    const timer = setTimeout(() => { seen = -1e9; fail(new Error('no frame')); }, 6000);
    waiters.push(info => {
      if (seen < 0) return true;
      seen++;
      const settled = performance.now() - lastTurn > 400;
      // A browser may count this from another zero, which would never be late enough.
      const known = Math.abs(performance.now() - info?.captureTime) < 3000;
      const fresh = known ? info.captureTime >= asked : seen >= 4;
      if (!fresh || !settled || !video.videoWidth) return false;
      clearTimeout(timer);
      done();
      return true;
    });
  });
}

// ---- The connection

let home = new URL('.', location.href).href; // where to connect; moves with the tunnel
let state = 'connecting'; // or 'connected', 'lost', 'closed', 'replaced'
let trouble = null; // why it does not work, for `help`
let hurry = () => {};

const phoneName = (async () => {
  const agent = navigator.userAgent;
  if (/iPhone/.test(agent)) return 'iPhone';
  if (/iPad/.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1)) return 'iPad';
  try {
    const { model } = await navigator.userAgentData.getHighEntropyValues(['model']);
    if (model) return /^SM-/.test(model) ? `Samsung ${model}` : model;
  } catch { /* not every browser has it */ }
  const model = /Android [\d.]+; (?:[a-z]{2}-[a-z]{2}; )?([^;)]{2,30}?)(?: Build|\)|;)/.exec(agent)?.[1];
  if (model && model !== 'K' && !/^(Mobile|Tablet)$/.test(model)) return model;
  return /Android/.test(agent) ? 'Android phone' : 'Phone';
})();

async function connect() {
  const pc = new RTCPeerConnection({ iceServers: [] });
  try {
    const channels = {
      control: pc.createDataChannel('control'),
      live: pc.createDataChannel('live', { ordered: false, maxPacketLifeTime: 250 }),
      still: pc.createDataChannel('still'),
    };
    channels.still.bufferedAmountLowThreshold = 256 * 1024;
    const open = Object.values(channels).map(channel => new Promise((done, fail) => {
      channel.onopen = done;
      channel.onclose = channel.onerror = () => fail(new Error('closed'));
    }));
    open.forEach(o => o.catch(() => {}));
    await pc.setLocalDescription(await pc.createOffer());
    // Without servers to ask, all addresses are there at once.
    await Promise.race([nap(1000), new Promise(done => {
      const look = () => { if (pc.iceGatheringState === 'complete') done(); };
      pc.onicegatheringstatechange = look;
      look();
    })]);
    const reply = await ask({ id: phoneId, page: pageId, name: await phoneName, offer: pc.localDescription.sdp });
    trouble = reply.hint || 'silent';
    await pc.setRemoteDescription({ type: 'answer', sdp: reply.answer });
    await Promise.race([Promise.all(open), nap(9000).then(() => { throw new Error('slow'); })]);
    return { pc, ...channels, heard: performance.now() };
  } catch (error) {
    pc.close();
    throw error;
  }
}

async function ask(body) {
  const stop = new AbortController();
  const timer = setTimeout(() => stop.abort(), 12000);
  trouble = 'unreachable';
  try {
    // As plain text, because the browser asks before it sends anything else to another address.
    const response = await fetch(`${home}connect`, {
      method: 'POST', body: JSON.stringify(body), signal: stop.signal,
      headers: { 'Content-Type': 'text/plain' }, credentials: 'omit', cache: 'no-store',
    });
    const reply = await response.json().catch(() => ({ error: 'gone' }));
    if (!response.ok) {
      trouble = reply.error;
      throw new Error(reply.error);
    }
    return reply;
  } finally {
    clearTimeout(timer);
  }
}

// Connects, and connects again whenever the connection is lost, for as long as the page is open.
async function stayConnected() {
  let failures = 0;
  for (;;) {
    try {
      const mine = await connect();
      failures = 0;
      trouble = null;
      const why = await use(mine);
      link = null;
      watched = false;
      mine.pc.close();
      state = why;
    } catch {
      failures++;
      state = failures > 1 ? 'lost' : state === 'connected' ? 'lost' : state;
    }
    show();
    if (state === 'closed' || state === 'replaced') await new Promise(again => { hurry = again; });
    else {
      const wait = Math.min(500 * 2 ** failures, 5000);
      await Promise.race([nap(wait), new Promise(now => { hurry = now; })]);
    }
    if (state !== 'lost') { state = 'connecting'; show(); }
  }
}

// Until it ends. Returns the state after that.
function use(mine) {
  return new Promise(end => {
    link = mine;
    link.end = end;
    state = 'connected';
    live.reset();
    mine.control.onmessage = event => {
      mine.heard = performance.now();
      const message = JSON.parse(event.data);
      switch (message.t) {
        case 'watch': watch(message.on); break;
        case 'take': stills.take(message.n); break;
        case 'got': live.got(message.n); break;
        case 'home': home = message.url; break;
        case 'bye': end('closed'); break;
        case 'replaced': end('replaced'); break;
      }
    };
    for (const channel of [mine.control, mine.live, mine.still]) {
      channel.onclose = channel.onerror = () => end('lost');
    }
    mine.pc.onconnectionstatechange = () => {
      if (['failed', 'closed'].includes(mine.pc.connectionState)) end('lost');
    };
    told = null;
    show();
  });
}

function say(message) {
  try { link?.control.send(JSON.stringify(message)); } catch { /* It is about to be lost. */ }
}

let lastWatched = 0;
function watch(on) {
  watched = on;
  lastWatched = performance.now();
  if (on && resting) openCamera();
  show();
}

let told = null;
function cameraState() {
  if (document.hidden) return 'hidden';
  if (problem) return problem;
  if (track?.muted && performance.now() - lastFrame > 2000) return 'stopped';
  return 'fine';
}

// ---- Once a second

async function look() {
  const now = performance.now();
  say({ t: 'here' });
  if (link && now - link.heard > 4000) link.end('lost');
  live.look();
  if (!started || document.hidden) { show(); return; }
  // Some browsers stop the video while the page is not on the screen, and leave it at that.
  if (track && video.paused) video.play().catch(() => {});
  // After the phone was locked or another app had the camera, it may stand still for good.
  const stuck = track && now - lastFrame > 4000;
  if ((stuck || problem === 'stopped') && now - lastOpened > 8000) openCamera();
  if (await mayRest(now)) {
    closeCamera();
    resting = true;
  }
  show();
}

// A camera that is on gets warm. But turning it on again must work without the user, who is not
// at the phone then: only if the browser says that it will not ask, which Safari usually does not.
async function mayRest(now) {
  if (!track || !link || watched || held || now - lastWatched < 180000 || stills.sending) return false;
  try {
    const answer = await navigator.permissions.query({ name: 'camera' });
    return answer.state === 'granted' && !watched;
  } catch { return false; }
}

// ---- Keeping the screen on

let lock = null;
let lockFailed = false;
async function stayAwake() {
  if (!started || document.hidden || (lock && !lock.released)) return;
  try {
    lock = await navigator.wakeLock.request('screen');
    lockFailed = false;
  } catch {
    lockFailed = !document.hidden;
  }
  show();
}

// ---- What the user sees

const COVER = {
  denied: ['This page may not use the camera. Allow the camera for this page in the settings of your browser, then try again.', 'Try again'],
  busy: ['Another app is using the camera. Close that app, then try again.', 'Try again'],
  missing: ['No camera was found on this device.', 'Try again'],
  stopped: ['The camera has stopped. Another app may be using it.', 'Try again'],
  resting: ['The camera is off to save the battery. It turns on by itself when stopenmotion needs it.', 'Turn on now'],
  starting: ['Starting the camera…', null],
};
const HELP = {
  unreachable: 'Your computer cannot be reached. Check the Wi-Fi of the phone. If you have closed stopenmotion, open it again and scan the new code.',
  gone: 'stopenmotion does not answer. If you have closed it, open it again and scan the new code.',
  silent: 'The page works, but the camera connection does not. Use the same Wi-Fi for phone and computer, not one for guests, and turn off any VPN. If a firewall is on, it has to let stopenmotion through.',
  blocked: 'Your computer does not let stopenmotion talk to this phone. On a Mac: open System Settings, Privacy & Security, Local Network, and turn on stopenmotion.',
  full: 'Too many phones are connected. Close the camera page on one of them.',
  network: 'Your computer is not in a network. Connect it to the Wi-Fi that this phone uses.',
  nonsense: 'This browser and stopenmotion do not understand each other. Update the browser, or use Safari on an iPhone and Chrome on other phones.',
};
HELP.away = HELP.gone;

let lastTurn = 0;
let shown = '';
function show() {
  if (!started) return;
  const camera = cameraState();
  if (link && camera !== told) {
    told = camera;
    say({ t: 'camera', camera });
  }

  const cover = problem || (resting ? 'resting' : cameraBusy ? 'starting' : null);
  let kind, title, text;
  if (state === 'connected') {
    if (problem) [kind, title, text] = ['bad', 'No picture', 'Your computer is connected, but the camera is not working.'];
    else if (watched) [kind, title, text] = ['used', 'In use', 'Your computer shows this picture. Leave this page open.'];
    else [kind, title, text] = ['good', 'Connected', 'Choose this phone as the camera in stopenmotion.'];
  } else if (state === 'closed') {
    [kind, title, text] = ['bad', 'stopenmotion was closed', 'Open it again on your computer and scan the new code.'];
  } else if (state === 'replaced') {
    [kind, title, text] = ['bad', 'Open somewhere else', 'This page is also open in another tab, which is used now. You can close this one.'];
  } else if (state === 'lost') {
    [kind, title, text] = ['bad', 'Not connected', `Trying again… ${HELP[trouble] || ''}`];
  } else if (problem || !thisTab.get('started')) {
    [kind, title, text] = ['wait', 'Not connected yet', 'This page connects as soon as the camera works.'];
  } else {
    [kind, title, text] = ['wait', 'Connecting…', 'This takes a few seconds.'];
  }

  // Only what has changed, because this runs all the time.
  const now = JSON.stringify([cover, kind, title, text, wasTurned(), lockFailed, toTurn(),
    video.videoWidth, video.videoHeight, innerWidth, innerHeight]);
  if (now === shown) return;
  shown = now;
  $('cover').hidden = !cover;
  if (cover) {
    $('cover-text').textContent = COVER[cover][0];
    $('cover-button').textContent = COVER[cover][1] || '';
    $('cover-button').hidden = !COVER[cover][1];
  }
  $('panel').className = kind;
  $('status-title').textContent = title;
  $('status-text').textContent = text;
  $('turned').hidden = !wasTurned();
  $('awake').hidden = !lockFailed;
  $('controls').hidden = !!problem;
  placeVideo();
}

function placeVideo() {
  const [w, h] = [video.videoWidth, video.videoHeight];
  if (!w) return;
  const box = $('stage').getBoundingClientRect();
  const angle = toTurn();
  const [across, down] = angle % 180 ? [h, w] : [w, h];
  const scale = Math.min(box.width / across, box.height / down);
  video.style.width = `${w * scale}px`;
  video.style.height = `${h * scale}px`;
  video.style.transform = `translate(-50%, -50%) rotate(${angle}deg)`;
}

$('cover-button').onclick = () => { stayAwake(); openCamera(); };
new ResizeObserver(placeVideo).observe($('stage'));
video.onresize = () => { lastTurn = performance.now(); show(); };
for (const [target, name] of [[window, 'orientationchange'], [window, 'resize'], [screen.orientation, 'change']]) {
  target?.addEventListener?.(name, () => {
    if (name !== 'resize') lastTurn = performance.now();
    show();
  });
}

document.addEventListener('visibilitychange', () => {
  if (!started) return;
  show();
  if (document.hidden) return;
  stayAwake();
  // Whatever has happened meanwhile: find out now, not in a few seconds.
  hurry();
  look();
});
window.addEventListener('online', () => hurry());
window.addEventListener('pagehide', () => say({ t: 'bye' }));
window.addEventListener('pageshow', event => { if (event.persisted) location.reload(); });

async function go() {
  started = true;
  $('start').hidden = true;
  $('work').hidden = false;
  show();
  stayAwake();
  await openCamera();
  // Without a camera there is nothing to offer yet.
  while (problem) await nap(300);
  thisTab.set('started', true);
  lastWatched = performance.now();
  stayConnected();
}

function tooOld(text) {
  $('start-text').textContent = text;
  $('go').hidden = $('start-hint').hidden = true;
}

if (!window.isSecureContext || !navigator.mediaDevices?.getUserMedia || !window.RTCPeerConnection
  || !HTMLCanvasElement.prototype.toBlob || !window.ResizeObserver) {
  tooOld('This browser cannot use the camera here. Open this page in Safari on an iPhone or in Chrome on other phones, and update it if it is old.');
} else {
  nextFrame();
  setInterval(look, 1000);
  $('go').onclick = go;
  // The browser may load the page again by itself, when nobody is at the phone.
  if (thisTab.get('started')) go();
}
