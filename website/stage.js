// The listening stage. Same model as iem-dspd/src/dsp/hrtf.rs, built from Web Audio nodes.
const SPEAKERS = { l: -30, r: 30 };
const HEAD_RADIUS = 0.0875; // metres
const SPEED_OF_SOUND = 343;

const slider = document.querySelector('#yaw');
const svg = document.querySelector('.stage svg');
const head = document.querySelector('#head');
const readout = document.querySelector('.stage output');
const play = document.querySelector('#play');
const effect = document.querySelector('#effect');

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

let audio;

function biquad(ctx, type, frequency, q) {
  const node = ctx.createBiquadFilter();
  node.type = type;
  node.frequency.value = frequency;
  node.Q.value = q;
  return node;
}

/** One bar of plucked chords, spread between the two channels. */
function makeLoop(ctx) {
  const rate = ctx.sampleRate;
  const notes = [[0, 220, 0], [0.5, 329.63, 1], [1, 440, 0], [1.5, 554.37, 1], [2, 293.66, 0], [2.5, 440, 1], [3, 587.33, 0], [3.5, 369.99, 1]];
  const buffer = ctx.createBuffer(2, rate * 4, rate);
  for (const [start, pitch, side] of notes) {
    // Karplus-Strong string
    const line = Float32Array.from({ length: Math.round(rate / pitch) }, () => Math.random() - 0.5);
    for (let i = 0, p = 0; i < rate * 1.6; i++) {
      const next = (p + 1) % line.length;
      const sample = line[p];
      line[p] = 0.498 * (line[p] + line[next]);
      p = next;
      const at = (start * rate + i) % buffer.length;
      buffer.getChannelData(side)[at] += sample * 0.6;
      buffer.getChannelData(1 - side)[at] += sample * 0.12;
    }
  }
  return buffer;
}

function start() {
  const ctx = new AudioContext();
  const source = new AudioBufferSourceNode(ctx, { buffer: makeLoop(ctx), loop: true });
  const split = ctx.createChannelSplitter(2);
  const merge = ctx.createChannelMerger(2);
  const wet = ctx.createGain();
  const dry = ctx.createGain();
  source.connect(dry).connect(ctx.destination);
  source.connect(split);
  const paths = {};
  ['l', 'r'].forEach((speaker, channel) => {
    paths[speaker] = {};
    ['l', 'r'].forEach((ear, output) => {
      const delay = ctx.createDelay(0.01);
      const shelf = biquad(ctx, 'highshelf', 1200, 0.71);
      const notch = biquad(ctx, 'peaking', 8000, 3.5);
      split.connect(delay, channel);
      delay.connect(shelf).connect(notch).connect(merge, 0, output);
      paths[speaker][ear] = { delay, shelf, notch };
    });
  });
  merge.connect(wet).connect(ctx.destination);
  source.start();
  audio = { ctx, wet, dry, paths };
}

function update() {
  const yaw = Number(slider.value);
  head.setAttribute('transform', `rotate(${yaw} 240 250)`);

  if (audio) {
    const { ctx, wet, dry, paths } = audio;
    const set = (param, value) => param.setTargetAtTime(value, ctx.currentTime, 0.02);
    for (const speaker of ['l', 'r']) {
      const { near, delay, shelf } = cues(SPEAKERS[speaker] - yaw);
      for (const ear of ['l', 'r']) {
        const path = paths[speaker][ear];
        const isNear = ear === near;
        set(path.delay.delayTime, isNear ? 0 : delay);
        set(path.shelf.gain, isNear ? shelf : -shelf);
        set(path.notch.gain, isNear ? -9 : -4);
      }
    }
    set(wet.gain, effect.checked ? 0.5 : 0);
    set(dry.gain, effect.checked ? 0 : 0.8);
  }

  const { near, delay, shelf } = cues(SPEAKERS.l - yaw);
  const ear = near === 'l' ? 'left' : 'right';
  const facing = yaw === 0 ? 'Facing forward' : `Head turned ${Math.abs(yaw)}° ${yaw < 0 ? 'left' : 'right'}`;
  const microseconds = Math.round(delay * 1e6);
  readout.textContent = microseconds === 0
    ? `${facing}: the left speaker is straight ahead, so it reaches both ears together.`
    : `${facing}: the left speaker reaches your ${ear} ear ${microseconds} µs sooner, with treble ${(2 * shelf).toFixed(0)} dB louder there.`;
}

slider.addEventListener('input', update);
effect.addEventListener('change', update);

play.addEventListener('click', async () => {
  if (!audio) start();
  else if (audio.ctx.state === 'running') await audio.ctx.suspend();
  else await audio.ctx.resume();
  const running = play.getAttribute('aria-pressed') !== 'true';
  play.setAttribute('aria-pressed', running);
  play.textContent = running ? 'Stop sample' : 'Play sample';
  update();
});

// Drag anywhere on the picture to turn the head.
let drag;
svg.addEventListener('pointerdown', (e) => {
  drag = { x: e.clientX, yaw: Number(slider.value) };
  svg.setPointerCapture(e.pointerId);
});
svg.addEventListener('pointermove', (e) => {
  if (!drag) return;
  slider.value = drag.yaw + (e.clientX - drag.x) * 0.4;
  update();
});
for (const end of ['pointerup', 'pointercancel']) svg.addEventListener(end, () => (drag = undefined));

update();
