// The playable demo: the daemon's signal path (iem-dspd/src/dsp) rebuilt from Web Audio nodes.
const HEAD_RADIUS = 0.0875; // metres
const SPEED_OF_SOUND = 343;
const $ = (id) => document.getElementById(id);
const wrap = (deg) => ((((deg + 180) % 360) + 360) % 360) - 180;
const calm = matchMedia('(prefers-reduced-motion: reduce)');
const dark = matchMedia('(prefers-color-scheme: dark)');

const speakers = { l: -30, r: 30 };
let yaw = 0;
let yawTarget = 0;

/** What a source at `azimuth` degrees does to the two ears. */
function cues(azimuth) {
  const angle = Math.abs(azimuth) * (Math.PI / 180);
  const bend = angle <= Math.PI / 2 ? angle : Math.PI - angle;
  return {
    near: azimuth <= 0 ? 'l' : 'r',
    delay: (HEAD_RADIUS / SPEED_OF_SOUND) * (bend + Math.sin(angle)),
    shelf: 10 * Math.sin(angle),
  };
}

/* ---------- Sound ---------- */

let audio;
let playing = false;

/** Eight bars: drums and bass in the middle, plucked strings hard left and right. */
function makeLoop(rate) {
  const beat = 60 / 104;
  const length = Math.round(rate * beat * 32);
  const left = new Float32Array(length);
  const right = new Float32Array(length);
  const add = (start, seconds, gainL, gainR, voice) => {
    const from = Math.round(start * beat * rate);
    for (let i = 0; i < seconds * rate; i++) {
      const value = voice(i / rate);
      left[(from + i) % length] += value * gainL;
      right[(from + i) % length] += value * gainR;
    }
  };
  const pluck = (hz) => {
    // Karplus-Strong string
    const line = Float32Array.from({ length: Math.round(rate / hz) }, () => Math.random() * 2 - 1);
    let p = 0;
    return () => {
      const next = (p + 1) % line.length;
      const value = line[p];
      line[p] = 0.4985 * (line[p] + line[next]);
      p = next;
      return value;
    };
  };
  const hz = (note) => 440 * 2 ** ((note - 69) / 12);
  const chords = [[45, 57, 60, 64, 67], [41, 57, 60, 65, 69], [48, 55, 60, 64, 67], [43, 55, 59, 62, 69]];

  for (let bar = 0; bar < 8; bar++) {
    const [root, ...notes] = chords[bar % 4];
    for (let step = 0; step < 16; step++) {
      const at = bar * 4 + step / 4;
      if (step % 4 === 0) add(at, 0.3, 0.75, 0.75, (t) => Math.sin(2 * Math.PI * (48 * t + 9 * (1 - Math.exp(-t * 32)))) * Math.exp(-t * 11));
      if (step % 8 === 4) add(at, 0.22, 0.26, 0.26, (t) => (Math.random() * 2 - 1) * Math.exp(-t * 22));
      if (step % 4 === 2) add(at, 0.06, 0.06, 0.2, (t) => (Math.random() * 2 - 1) * Math.exp(-t * 70));
      if (step % 4 === 0) add(at, 0.06, 0.16, 0.03, (t) => (Math.random() * 2 - 1) * Math.exp(-t * 90));
      if ([0, 3, 6, 10, 12].includes(step)) {
        const f = hz(root - 12);
        add(at, 0.42, 0.34, 0.34, (t) => (Math.sin(2 * Math.PI * f * t) + 0.35 * Math.sin(4 * Math.PI * f * t)) * Math.min(1, t * 200) * Math.exp(-t * 5));
      }
      if (step % 2 === 0) {
        const isLeft = step % 4 === 0;
        const note = notes[(step / 2 + bar) % 4] + (step % 6 === 0 ? 12 : 0);
        add(at, 1.1, isLeft ? 0.42 : 0.02, isLeft ? 0.02 : 0.42, pluck(hz(note)));
      }
    }
  }
  const peak = Math.max(...[left, right].map((c) => c.reduce((m, v) => Math.max(m, Math.abs(v)), 0)));
  const buffer = new AudioBuffer({ length, sampleRate: rate, numberOfChannels: 2 });
  [left, right].forEach((channel, i) => buffer.copyToChannel(channel.map((v) => (v / peak) * 0.9), i));
  return buffer;
}

function setBuffer(buffer) {
  audio.source?.stop();
  audio.source = new AudioBufferSourceNode(audio.ctx, { buffer, loop: true });
  audio.source.connect(audio.input);
  audio.source.start();
}

function startAudio() {
  const ctx = new AudioContext();
  const biquad = (type, frequency, Q) => new BiquadFilterNode(ctx, { type, frequency, Q });
  const input = new GainNode(ctx, { gain: 1 });
  const eq = bands.map((band) => biquad(band.type, band.freq, band.q));
  const split = new ChannelSplitterNode(ctx, { numberOfOutputs: 2 });
  const merge = new ChannelMergerNode(ctx, { numberOfInputs: 2 });
  const wet = new GainNode(ctx, { gain: 0 });
  const dry = new GainNode(ctx, { gain: 0 });
  const limiter = new DynamicsCompressorNode(ctx, { threshold: -4, knee: 3, ratio: 20, attack: 0.002, release: 0.12 });
  const master = new GainNode(ctx, { gain: 0 });

  [input, ...eq, split].reduce((from, to) => from.connect(to));
  eq.at(-1).connect(dry).connect(limiter);
  merge.connect(wet).connect(limiter).connect(master).connect(ctx.destination);

  const paths = {};
  const meters = {};
  ['l', 'r'].forEach((speaker, channel) => {
    meters[speaker] = new AnalyserNode(ctx, { fftSize: 1024 });
    split.connect(meters[speaker], channel);
    paths[speaker] = {};
    ['l', 'r'].forEach((ear, output) => {
      const delay = new DelayNode(ctx, { maxDelayTime: 0.01 });
      const shelf = biquad('highshelf', 1200, 0.71);
      const notch = biquad('peaking', 8000, 3.5);
      split.connect(delay, channel);
      delay.connect(shelf).connect(notch).connect(merge, 0, output);
      paths[speaker][ear] = { delay, shelf, notch };
    });
  });
  audio = { ctx, input, eq, wet, dry, master, paths, meters };
  setBuffer(makeLoop(ctx.sampleRate));
}

function updateAudio() {
  if (!audio) return;
  const { ctx, eq, wet, dry, master, paths } = audio;
  const set = (param, value, time = 0.02) => param.setTargetAtTime(value, ctx.currentTime, time);
  for (const speaker of ['l', 'r']) {
    const { near, delay, shelf } = cues(wrap(speakers[speaker] - yaw));
    for (const ear of ['l', 'r']) {
      const path = paths[speaker][ear];
      const isNear = ear === near;
      set(path.delay.delayTime, isNear ? 0 : delay);
      set(path.shelf.gain, isNear ? shelf : -shelf);
      set(path.notch.gain, isNear ? -9 : -4);
    }
  }
  eq.forEach((filter, i) => {
    set(filter.frequency, bands[i].freq);
    set(filter.gain, $('tuning').checked ? bands[i].gain : 0);
  });
  set(wet.gain, $('effect').checked ? 0.55 : 0);
  set(dry.gain, $('effect').checked ? 0 : 0.85);
  set(master.gain, playing ? 0.8 : 0, 0.12);
}

async function setPlaying(next) {
  playing = next;
  $('play').textContent = playing ? 'Stop' : 'Play the demo';
  try {
    if (!audio) startAudio();
    if (playing) await audio.ctx.resume();
  } catch (error) {
    playing = false;
    $('play').textContent = 'Play the demo';
    $('status').textContent = `Your browser couldn't start audio: ${error.message}`;
    return;
  }
  updateAudio();
  if (playing) describe();
  else setTimeout(() => playing || audio.ctx.suspend(), 700);
}

$('play').addEventListener('click', () => setPlaying(!playing));
for (const id of ['effect', 'tuning']) $(id).addEventListener('change', updateAudio);
$('file').addEventListener('change', async ({ target }) => {
  const [file] = target.files;
  if (!file) return;
  await setPlaying(true);
  if (!audio) return;
  try {
    setBuffer(await audio.ctx.decodeAudioData(await file.arrayBuffer()));
    $('status').textContent = `Playing ${file.name}. The file stays in your browser.`;
  } catch {
    $('status').textContent = `This browser can't play ${file.name}. Try an MP3, FLAC or WAV file.`;
  }
  target.value = '';
});

/* ---------- Head and speakers ---------- */

const room = $('room');
const knobs = { l: $('spk-l'), r: $('spk-r') };

function describe() {
  const { near, delay, shelf } = cues(wrap(speakers.l - yaw));
  const microseconds = Math.round(delay * 1e6);
  $('status').textContent = microseconds < 15
    ? 'The left speaker is straight ahead or behind: it reaches both ears together.'
    : `The left speaker reaches your ${near === 'l' ? 'left' : 'right'} ear ${microseconds} µs sooner, with treble ${Math.round(2 * shelf)} dB louder there.`;
}

function place() {
  const radius = room.clientWidth * 0.42;
  for (const side of ['l', 'r']) {
    const angle = speakers[side] * (Math.PI / 180);
    knobs[side].style.transform = `translate(${Math.sin(angle) * radius}px, ${-Math.cos(angle) * radius}px)`;
    knobs[side].setAttribute('aria-valuenow', Math.round(speakers[side]));
    knobs[side].setAttribute('aria-valuetext', `${Math.round(speakers[side])} degrees`);
  }
  $('head').style.transform = `rotate(${yaw}deg)`;
  $('hero').style.setProperty('--sep', Math.abs(Math.sin(yaw * (Math.PI / 180))).toFixed(3));
}

/** Direction from the head to a pointer, in degrees clockwise from the front. */
function bearing(event) {
  const box = room.getBoundingClientRect();
  const x = event.clientX - box.left - box.width / 2;
  const y = event.clientY - box.top - box.height / 2;
  return Math.hypot(x, y) < 20 ? undefined : Math.atan2(x, -y) * (180 / Math.PI);
}

function turnTo(degrees) {
  if (degrees === undefined) return;
  yawTarget = degrees;
  $('yaw').value = Math.round(degrees);
  wake();
}

let held;
$('hero').addEventListener('pointermove', (event) => {
  if (held) {
    const angle = bearing(event);
    if (angle !== undefined) speakers[held] = angle;
    wake();
  } else if (!event.target.closest('.deck, a') && (event.pointerType === 'mouse' || event.target.closest('#room'))) {
    turnTo(bearing(event));
  }
});
room.addEventListener('pointerdown', (event) => event.target === room && turnTo(bearing(event)));
for (const side of ['l', 'r']) {
  knobs[side].addEventListener('pointerdown', (event) => {
    held = side;
    $('orbit').checked = false;
    knobs[side].setPointerCapture(event.pointerId);
  });
  knobs[side].addEventListener('lostpointercapture', () => (held = undefined));
  knobs[side].addEventListener('keydown', (event) => {
    const step = { ArrowRight: 5, ArrowUp: 5, ArrowLeft: -5, ArrowDown: -5 }[event.key];
    if (!step) return;
    event.preventDefault();
    speakers[side] = wrap(speakers[side] + step);
    wake();
  });
}
$('yaw').addEventListener('input', () => turnTo(Number($('yaw').value)));
$('orbit').addEventListener('change', () => wake());

/* ---------- Equalizer ---------- */

const graph = document.querySelector('.eq');
const dots = [...graph.querySelectorAll('circle')];
const preset = dots.map(({ dataset: d }) => ({ type: d.type, freq: +d.freq, gain: +d.gain, q: +d.q }));
const bands = preset.map((band) => ({ ...band }));
// Same plot area as the static graph: 20 Hz to 20 kHz, +6 to -6 dB.
const toX = (hz) => 50 + (930 * Math.log10(hz / 20)) / 3;
const toY = (db) => 20 + ((6 - db) * 280) / 12;
const clamp = (value, low, high) => Math.min(high, Math.max(low, value));
const sweep = Float32Array.from({ length: 241 }, (_, i) => 20 * 1000 ** (i / 240));
const scratch = new OfflineAudioContext(1, 1, 48000);

function response(frequencies) {
  const total = new Float32Array(frequencies.length);
  const magnitude = new Float32Array(frequencies.length);
  for (const band of bands) {
    new BiquadFilterNode(scratch, { type: band.type, frequency: band.freq, gain: band.gain, Q: band.q })
      .getFrequencyResponse(frequencies, magnitude, new Float32Array(frequencies.length));
    magnitude.forEach((m, i) => (total[i] += 20 * Math.log10(m)));
  }
  return total;
}

function drawEq() {
  const points = [...response(sweep)].map((db, i) => `${toX(sweep[i]).toFixed(1)} ${toY(clamp(db, -7, 7)).toFixed(1)}`);
  graph.querySelector('.curve').setAttribute('d', `M${points.join('L')}`);
  const levels = response(Float32Array.from(bands, (band) => band.freq));
  dots.forEach((dot, i) => {
    dot.setAttribute('cx', toX(bands[i].freq));
    dot.setAttribute('cy', toY(clamp(levels[i], -6, 6)));
    dot.setAttribute('aria-valuenow', bands[i].gain.toFixed(1));
    dot.setAttribute('aria-valuetext', bandText(bands[i]));
  });
  updateAudio();
}
const bandText = ({ freq, gain }) => `${Math.round(freq)} Hz, ${gain > 0 ? '+' : ''}${gain.toFixed(1)} dB`;

graph.setAttribute('role', 'group');
dots.forEach((dot, i) => {
  for (const [name, value] of Object.entries({ role: 'slider', tabindex: 0, 'aria-label': `Band ${i + 1} gain`, 'aria-valuemin': -12, 'aria-valuemax': 12 })) dot.setAttribute(name, value);
  const change = (values) => {
    Object.assign(bands[i], values);
    $('tuning').checked = true;
    drawEq();
    $('band').textContent = bandText(bands[i]);
  };
  let from;
  dot.addEventListener('pointerdown', (event) => {
    event.preventDefault();
    dot.focus({ preventScroll: true });
    dot.setPointerCapture(event.pointerId);
    dot.classList.add('held');
    from = { x: event.clientX, y: event.clientY, ...bands[i] };
  });
  dot.addEventListener('pointermove', (event) => {
    if (!from) return;
    const scale = 1000 / graph.clientWidth;
    change({
      freq: clamp(from.freq * 1000 ** (((event.clientX - from.x) * scale) / 930), 20, 20000),
      gain: clamp(from.gain - ((event.clientY - from.y) * scale * 12) / 280, -12, 12),
    });
  });
  dot.addEventListener('lostpointercapture', () => {
    from = undefined;
    dot.classList.remove('held');
  });
  dot.addEventListener('keydown', (event) => {
    const step = { ArrowUp: 0.5, ArrowRight: 0.5, ArrowDown: -0.5, ArrowLeft: -0.5 }[event.key];
    if (!step) return;
    event.preventDefault();
    change({ gain: clamp(bands[i].gain + step, -12, 12) });
  });
});
$('flat').addEventListener('click', () => {
  bands.forEach((band) => (band.gain = 0));
  drawEq();
});
$('preset').addEventListener('click', () => {
  preset.forEach((band, i) => Object.assign(bands[i], band));
  drawEq();
});

/* ---------- Waves ---------- */

const HISTORY = 64; // loudness samples, newest first
const TICK = 0.12; // seconds between them
const SPEED = 150; // pixels per second
const SPACING = 60; // under 3 rings a second pass any point, which is safe for photosensitive people
const history = { l: new Float32Array(HISTORY), r: new Float32Array(HISTORY) };
const canvas = $('waves');
const gl = canvas.getContext('webgl2', { alpha: false, antialias: false });
let uniform;

function setupWaves() {
  const program = gl.createProgram();
  const shader = (type, source) => {
    const s = gl.createShader(type);
    gl.shaderSource(s, `#version 300 es\nprecision highp float;\n${source}`);
    gl.compileShader(s);
    gl.attachShader(program, s);
  };
  shader(gl.VERTEX_SHADER, 'void main(){vec2 p=vec2(gl_VertexID%2,gl_VertexID/2)*4.-1.;gl_Position=vec4(p,0,1);}');
  shader(gl.FRAGMENT_SHADER, `
    uniform vec2 size, spkL, spkR, head;
    uniform float scale, headR, time, lead, night;
    uniform float histL[${HISTORY}], histR[${HISTORY}];
    out vec4 color;
    float level(float h[${HISTORY}], float d) {
      float i = clamp(d / (${SPEED}. * ${TICK}) + lead, 0., ${HISTORY - 2}.);
      return mix(h[int(i)], h[int(i) + 1], fract(i));
    }
    // Ink coverage of one speaker's rings. Louder moments print thicker rings that travel outward.
    float rings(vec2 p, vec2 s, float h[${HISTORY}]) {
      vec2 v = p - s;
      float d = length(v);
      float phase = abs(fract((d - time * ${SPEED}.) / ${SPACING}.) - .5);
      float width = .05 + .4 * level(h, d);
      float aa = 1. / ${SPACING}.;
      // The head blocks what lies behind it.
      vec2 toHead = head - s;
      float along = dot(v, normalize(toHead));
      float across = abs(v.x * toHead.y - v.y * toHead.x) / length(toHead);
      float shade = smoothstep(length(toHead), length(toHead) + headR, along) * (1. - smoothstep(headR * .7, headR * 1.5, across));
      return (1. - smoothstep(width - aa, width + aa, phase)) * exp(-d / 620.) * (1. - .85 * shade);
    }
    void main() {
      vec2 p = vec2(gl_FragCoord.x, size.y - gl_FragCoord.y) / scale;
      float l = rings(p, spkL, histL), r = rings(p, spkR, histR);
      vec3 day = vec3(1) * mix(vec3(1), vec3(.30, .52, 1.), l) * mix(vec3(1), vec3(1., .42, .38), r);
      vec3 dusk = vec3(.063, .082, .114) + vec3(.10, .27, .75) * l + vec3(.72, .15, .13) * r;
      color = vec4(mix(day, dusk, night), 1);
    }`);
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return;
  gl.useProgram(program);
  const at = (name) => gl.getUniformLocation(program, name);
  uniform = Object.fromEntries(['size', 'spkL', 'spkR', 'head', 'scale', 'headR', 'time', 'lead', 'night', 'histL', 'histR'].map((n) => [n, at(n)]));
}
if (gl) setupWaves();

const samples = new Float32Array(1024);
function loudness(side) {
  if (!playing || !audio) return 0.12;
  audio.meters[side].getFloatTimeDomainData(samples);
  return Math.min(1, 3.2 * Math.sqrt(samples.reduce((sum, v) => sum + v * v, 0) / samples.length));
}

function drawWaves(time) {
  if (!uniform) return;
  const scale = Math.min(devicePixelRatio, 1.5);
  const width = Math.round(canvas.clientWidth * scale);
  const height = Math.round(canvas.clientHeight * scale);
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
    gl.viewport(0, 0, width, height);
  }
  const x = room.offsetLeft + room.offsetWidth / 2;
  const y = room.offsetTop + room.offsetHeight / 2;
  const radius = room.clientWidth * 0.42;
  for (const [name, side] of [['spkL', 'l'], ['spkR', 'r']]) {
    const angle = speakers[side] * (Math.PI / 180);
    gl.uniform2f(uniform[name], x + Math.sin(angle) * radius, y - Math.cos(angle) * radius);
  }
  gl.uniform2f(uniform.size, width, height);
  gl.uniform2f(uniform.head, x, y);
  gl.uniform1f(uniform.scale, scale);
  gl.uniform1f(uniform.headR, room.clientWidth * 0.12);
  gl.uniform1f(uniform.time, time % 1000);
  gl.uniform1f(uniform.lead, sinceTick / TICK);
  gl.uniform1f(uniform.night, dark.matches ? 1 : 0);
  gl.uniform1fv(uniform.histL, history.l);
  gl.uniform1fv(uniform.histR, history.r);
  gl.drawArrays(gl.TRIANGLES, 0, 3);
}

/* ---------- Frame loop ---------- */

let frame;
let visible = true;
let last = 0;
let clock = 0;
let sinceTick = 0;
let sinceText = 0;
for (const side of ['l', 'r']) history[side].fill(0.12);

function tick(now) {
  frame = undefined;
  const dt = Math.min(0.05, (now - last) / 1000);
  last = now;

  const gap = wrap(yawTarget - yaw);
  yaw = Math.abs(gap) < 0.1 ? yawTarget : wrap(yaw + gap * (calm.matches ? 1 : 1 - Math.exp(-dt * 12)));
  const spinning = $('orbit').checked;
  if (spinning) for (const side of ['l', 'r']) speakers[side] = wrap(speakers[side] + dt * 60);

  if (!calm.matches) {
    const flow = playing ? dt : dt / 3;
    clock += flow;
    sinceTick += flow;
    while (sinceTick >= TICK) {
      sinceTick -= TICK;
      for (const side of ['l', 'r']) {
        history[side].copyWithin(1, 0);
        history[side][0] = loudness(side);
      }
    }
  }
  place();
  updateAudio();
  drawWaves(clock);
  sinceText += dt;
  if (playing && sinceText > 0.4 && yaw !== described) {
    sinceText = 0;
    described = yaw;
    describe();
  }
  if (!calm.matches || spinning || yaw !== yawTarget) wake();
}
let described = 0;

function wake() {
  if (visible) frame ??= requestAnimationFrame(tick);
}

new IntersectionObserver(([entry]) => {
  visible = entry.isIntersecting;
  wake();
}).observe($('hero'));
for (const query of [calm, dark]) query.addEventListener('change', wake);
addEventListener('resize', wake);

drawEq();
wake();
