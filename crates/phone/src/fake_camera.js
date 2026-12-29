// For tests: a camera whose picture has as much detail as a real one, a colour in each corner to
// see which way up it is, and the time as black and white blocks.
(() => {
  const fake = window.fake = { width: 3840, height: 2160, rate: 30, opened: 0, fail: null, still: false, makers: [] };
  // `before` scripts run again when the page is loaded again; this survives.
  Object.assign(fake, JSON.parse(sessionStorage.getItem('fake') || '{}'));

  const tile = document.createElement('canvas');
  tile.width = tile.height = 512;
  const pen = tile.getContext('2d');
  const noise = pen.createImageData(512, 512);
  for (let i = 0; i < noise.data.length; i += 4) {
    const wave = 110 + 40 * Math.sin(i / 90) + 30 * Math.sin(i / 4096);
    for (let c = 0; c < 3; c++) noise.data[i + c] = wave + Math.random() * 22;
    noise.data[i + 3] = 255;
  }
  pen.putImageData(noise, 0, 0);

  function paint(pen, w, h, count) {
    pen.fillStyle = pen.createPattern(tile, 'repeat');
    pen.setTransform(1, 0, 0, 1, count % 512, 0);
    pen.fillRect(-512, 0, w + 512, h);
    pen.setTransform(1, 0, 0, 1, 0, 0);
    const [a, b] = [w / 8, h / 8];
    for (const [colour, x, y] of [['#f00', 0, 0], ['#0f0', w - a, 0], ['#00f', 0, h - b], ['#fff', w - a, h - b]]) {
      pen.fillStyle = colour;
      pen.fillRect(x, y, a, b);
    }
    const now = Date.now() % 2 ** 24;
    for (let bit = 0; bit < 24; bit++) {
      pen.fillStyle = now & (1 << bit) ? '#fff' : '#000';
      pen.fillRect(w * (0.2 + bit * 0.025), h * 0.45, w * 0.025 + 1, h * 0.1);
    }
  }

  navigator.mediaDevices.getUserMedia = async wish => {
    fake.wish = wish;
    if (fake.fail) throw new DOMException('fake', fake.fail);
    fake.opened++;
    fake.still = false;
    const canvas = document.createElement('canvas');
    const pen = canvas.getContext('2d', { alpha: false });
    let count = 0;
    const draw = () => {
      if (fake.still) return;
      if (canvas.width !== fake.width || canvas.height !== fake.height) {
        canvas.width = fake.width;
        canvas.height = fake.height;
      }
      paint(pen, canvas.width, canvas.height, count++);
    };
    draw();
    const timer = setInterval(draw, 1000 / fake.rate);
    const stream = canvas.captureStream(fake.rate);
    const track = stream.getVideoTracks()[0];
    const stop = track.stop.bind(track);
    track.stop = () => { clearInterval(timer); stop(); };
    fake.track = track;
    fake.settings = { focusMode: 'continuous', exposureMode: 'continuous', whiteBalanceMode: 'continuous',
      focusDistance: 3, exposureTime: 100, iso: 200, colorTemperature: 4000, zoom: 1, torch: false };
    if (fake.able) {
      const modes = ['continuous', 'manual'];
      const range = { min: 1, max: 5000, step: 0.1 };
      const plain = track.getSettings.bind(track);
      track.getCapabilities = () => ({ focusMode: modes, exposureMode: modes, whiteBalanceMode: modes, torch: true,
        focusDistance: range, exposureTime: range, iso: range, colorTemperature: range, zoom: { min: 1, max: 8, step: 0.1 } });
      track.getSettings = () => ({ ...plain(), ...fake.settings });
      track.applyConstraints = async ({ advanced = [] }) => Object.assign(fake.settings, ...advanced);
    }
    return stream;
  };
})();
