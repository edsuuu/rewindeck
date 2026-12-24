const HORIZON = 0.54;
const SPEED = 9;
const PINES = 14;
const SPACING = 4;
const REWIND_SPEED = 0.04;
const FADE_TO_NIGHT = 1800;

const SKY = [
  { at: 0, top: [0.012, 0.024, 0.055], low: [0.06, 0.1, 0.17], light: [0.2, 0.25, 0.36] },
  { at: 0.42, top: [0.02, 0.055, 0.11], low: [0.3, 0.22, 0.26], light: [0.36, 0.4, 0.48] },
  { at: 0.72, top: [0.035, 0.11, 0.17], low: [0.84, 0.5, 0.34], light: [0.7, 0.7, 0.72] },
  { at: 1, top: [0.05, 0.16, 0.22], low: [0.93, 0.72, 0.5], light: [1, 1, 1] },
];
const RIDGES = [
  { color: [0.38, 0.49, 0.5], height: 0.17, frequency: 3.1, speed: 0.004 },
  { color: [0.2, 0.35, 0.37], height: 0.11, frequency: 5.3, speed: 0.01 },
  { color: [0.1, 0.22, 0.24], height: 0.06, frequency: 9.7, speed: 0.022 },
];
const HAZE_TINT = [0.84, 0.86, 0.96];
const GRASS = [[0.13, 0.24, 0.2], [0.15, 0.27, 0.22]];
const ROAD = [[0.19, 0.21, 0.23], [0.21, 0.23, 0.25]];
const PAINT = [0.9, 0.86, 0.76];
const PINE = [0.05, 0.13, 0.13];

export const METEOR = { at: 1440, reach: 45 };

const clamp = (value) => Math.min(1, Math.max(0, value));
const wrap = (value, size) => ((value % size) + size) % size;
const mix = (from, to, amount) => from.map((channel, index) => channel + (to[index] - channel) * clamp(amount));
const times = (color, light) => color.map((channel, index) => channel * light[index]);
const css = (color, alpha = 1) => `rgb(${color.map((channel) => Math.round(clamp(channel) * 255)).join(' ')} / ${alpha})`;

export class Scene {
  constructor(canvas) {
    this.canvas = canvas;
    this.context = canvas.getContext('2d', { alpha: false });
  }

  resize(width, height, stage, ratio) {
    this.width = Math.round(width * ratio);
    this.height = Math.round(height * ratio);
    this.unit = stage * ratio;
    this.canvas.width = this.width;
    this.canvas.height = this.height;
  }

  draw(elapsed, back) {
    this.left = 0;
    this.right = this.width;
    this.center = this.width / 2;
    this.paint(elapsed, back);
  }

  drawCell(left, width, elapsed, back) {
    this.left = left;
    this.right = left + width;
    this.center = left + width / 2;
    this.context.save();
    this.context.beginPath();
    this.context.rect(left, 0, width, this.height);
    this.context.clip();
    this.paint(elapsed, back);
    this.context.restore();
  }

  paint(elapsed, back) {
    this.time = 4000 + elapsed - back * REWIND_SPEED;
    this.dawn = 1 - back / FADE_TO_NIGHT;
    this.aspect = (this.right - this.left) / this.unit;
    this.palette();
    this.sky();
    this.stars();
    this.meteor(back);
    this.sun();
    this.ridges();
    this.ground();
    this.headlights();
    this.pines();
    this.car();
  }

  palette() {
    const next = Math.max(1, SKY.findIndex((key) => key.at >= this.dawn));
    const [from, to] = [SKY[next - 1], SKY[next]];
    const amount = (this.dawn - from.at) / (to.at - from.at);
    this.top = mix(from.top, to.top, amount);
    this.low = mix(from.low, to.low, amount);
    this.light = mix(from.light, to.light, amount);
    this.haze = times(this.low, HAZE_TINT);
    this.night = clamp(1 - this.dawn / 0.75);
  }

  x(u) {
    return this.center + u * this.unit;
  }

  sky() {
    const gradient = this.context.createLinearGradient(0, 0, 0, HORIZON * this.unit);
    for (let stop = 0; stop <= 8; stop++) {
      gradient.addColorStop(stop / 8, css(mix(this.top, this.low, (stop / 8) ** 1.6)));
    }
    this.context.fillStyle = gradient;
    this.context.fillRect(this.left, 0, this.right - this.left, HORIZON * this.unit + 1);
  }

  stars() {
    const strength = clamp(1 - this.dawn / 0.6);
    if (strength === 0) return;
    this.context.fillStyle = css([0.92, 0.95, 1]);
    for (let star = 1; star <= 150; star++) {
      const u = (wrap(star * 0.618034, 1) - 0.5) * Math.max(this.aspect, 1);
      const v = wrap(star * 0.754878, 1) ** 1.4 * 0.42;
      const size = (0.0009 + 0.0016 * wrap(star * 0.3247, 1) ** 3) * this.unit;
      this.context.globalAlpha = strength * (0.35 + 0.65 * wrap(star * 0.5698, 1));
      this.context.fillRect(this.x(u), v * this.unit, Math.max(size, 0.8), Math.max(size, 0.8));
    }
    this.context.globalAlpha = 1;
  }

  meteor(back) {
    const along = (METEOR.at + METEOR.reach - back) / (2 * METEOR.reach);
    if (along <= 0 || along >= 1) return;
    const u = Math.min(this.aspect * 0.4, 0.72) - along * 0.34;
    const v = 0.17 + along * 0.17;
    const tail = 0.3 * Math.sin(along * Math.PI);
    const [headX, headY, tailX, tailY] = [this.x(u), v * this.unit, this.x(u + tail * 0.9), (v - tail * 0.42) * this.unit];
    const gradient = this.context.createLinearGradient(headX, headY, tailX, tailY);
    gradient.addColorStop(0, css([1, 1, 0.95]));
    gradient.addColorStop(1, css([0.7, 0.85, 1], 0));
    this.context.strokeStyle = gradient;
    this.context.lineWidth = Math.max(0.006 * this.unit, 1.2);
    this.context.lineCap = 'round';
    this.context.beginPath();
    this.context.moveTo(headX, headY);
    this.context.lineTo(tailX, tailY);
    this.context.stroke();
  }

  sun() {
    const height = 0.27 + 0.36 * ((1 - this.dawn) / 0.65);
    if (height > 0.9) return;
    const [x, y] = [this.x(Math.min(0.36, this.aspect / 2 - 0.12)), height * this.unit];
    const glow = this.context.createRadialGradient(x, y, 0, x, y, 0.4 * this.unit);
    for (let stop = 0; stop <= 5; stop++) {
      glow.addColorStop(stop / 5, css([1, 0.8, 0.56], 0.55 * (1 - stop / 5) ** 2));
    }
    this.context.fillStyle = glow;
    this.context.fillRect(this.left, 0, this.right - this.left, HORIZON * this.unit);
    this.context.fillStyle = css(mix([1, 0.72, 0.46], [1, 0.95, 0.82], (this.dawn - 0.6) / 0.3));
    this.context.beginPath();
    this.context.arc(x, y, 0.054 * this.unit, 0, Math.PI * 2);
    this.context.fill();
  }

  ridges() {
    const step = Math.max(2, this.unit / 160);
    for (const ridge of RIDGES) {
      const color = times(ridge.color, this.light);
      const gradient = this.context.createLinearGradient(0, (HORIZON - ridge.height) * this.unit, 0, HORIZON * this.unit);
      gradient.addColorStop(0, css(mix(this.haze, color, 0.55 + ridge.height * 2.5)));
      gradient.addColorStop(1, css(mix(this.haze, color, 0.55)));
      this.context.fillStyle = gradient;
      this.context.beginPath();
      this.context.moveTo(this.left, HORIZON * this.unit + 1);
      for (let x = this.left; x <= this.right + step; x += step) {
        const phase = ((x - this.center) / this.unit + 0.9 + this.time * ridge.speed) * ridge.frequency;
        const wave = 0.62 + 0.24 * Math.sin(phase) + 0.1 * Math.sin(phase * 2.3 + 1) + 0.04 * Math.sin(phase * 7.1);
        this.context.lineTo(x, (HORIZON - ridge.height * wave) * this.unit);
      }
      this.context.lineTo(this.right + step, HORIZON * this.unit + 1);
      this.context.fill();
    }
  }

  bend(depth) {
    return 0.01 * Math.sin(this.time * 0.22) * Math.min((depth / 6) ** 2, 9);
  }

  ground() {
    const travelled = this.time * SPEED;
    const [grass, road] = [GRASS, ROAD].map((pair) => pair.map((color) => times(color, this.light)));
    const paint = times(PAINT, mix(this.light, [1, 1, 1], 0.25));
    const fill = (color, from, to, row) => {
      this.context.fillStyle = css(color);
      this.context.fillRect(from, row, to - from, 1);
    };
    for (let row = Math.floor(HORIZON * this.unit); row < this.height; row++) {
      const below = Math.max((row + 0.5) / this.unit - HORIZON, 0.001);
      const depth = 0.5 / below;
      const along = depth + travelled;
      const band = wrap(along / 3, 2) < 1 ? 1 : 0;
      const middle = this.x(this.bend(depth));
      const half = below * this.unit;
      const fog = (depth - 3) / 40;
      fill(mix(grass[band], this.haze, fog), this.left, this.right, row);
      fill(mix(paint, this.haze, fog), middle - 1.55 * half, middle + 1.55 * half, row);
      fill(mix(road[band], this.haze, fog), middle - 1.47 * half, middle + 1.47 * half, row);
      if (wrap(along / 2.4, 1) < 0.5) {
        fill(mix(paint, this.haze, fog), middle - 0.03 * half, middle + 0.03 * half, row);
      }
    }
  }

  headlights() {
    if (this.night === 0) return;
    const beam = this.context.createRadialGradient(0, 0, 0, 0, 0, 0.2 * this.unit);
    beam.addColorStop(0, css([1, 0.9, 0.66], 0.5 * this.night));
    beam.addColorStop(1, css([1, 0.9, 0.66], 0));
    this.context.save();
    this.context.translate(this.x(this.carCenter() * 0.85), 0.69 * this.unit);
    this.context.scale(1, 0.55);
    this.context.fillStyle = beam;
    this.context.fillRect(-0.2 * this.unit, -0.2 * this.unit, 0.4 * this.unit, 0.4 * this.unit);
    this.context.restore();
  }

  trapezoid(center, top, bottom, above, below, color) {
    this.context.fillStyle = css(color);
    this.context.beginPath();
    this.context.moveTo(this.x(center - above), top * this.unit);
    this.context.lineTo(this.x(center + above), top * this.unit);
    this.context.lineTo(this.x(center + below), bottom * this.unit);
    this.context.lineTo(this.x(center - below), bottom * this.unit);
    this.context.fill();
  }

  pines() {
    const travelled = this.time * SPEED;
    const first = Math.ceil(travelled / SPACING);
    const pine = times(PINE, this.light);
    for (let index = PINES - 1; index >= 0; index--) {
      const number = first + index;
      const depth = number * SPACING - travelled + 0.9;
      const below = 0.5 / depth;
      const base = HORIZON + below;
      const color = mix(pine, this.haze, (depth - 3) / 70);
      for (const side of [-1, 1]) {
        const variation = Math.sin(number * 12.9 + side * 4.1);
        const center = this.bend(depth) + side * below * (2.5 + 0.5 * variation);
        const tall = below * (2.1 + 0.5 * variation);
        if (Math.abs(center) - tall > this.aspect / 2) continue;
        this.trapezoid(center, base - tall * 0.2, base, tall * 0.03, tall * 0.03, color);
        for (const [top, bottom, half] of [[0.52, 0.12, 0.25], [0.76, 0.36, 0.19], [1, 0.62, 0.13]]) {
          this.trapezoid(center, base - tall * top, base - tall * bottom, 0, tall * half, color);
        }
      }
    }
  }

  carCenter() {
    return 0.008 * Math.sin((this.time * 0.9 * Math.PI) / 3) + 0.1 * Math.min(this.aspect, 1.8);
  }

  car() {
    const center = this.carCenter();
    const lift = 0.7 + 0.0015 * Math.sin(this.time * 11);
    const light = mix(this.light, [1, 1, 1], 0.15);
    const part = (middle, top, bottom, above, below, color) => this.trapezoid(middle, lift + top, lift + bottom, above, below, times(color, light));
    this.trapezoid(center, 0.872, 0.886, 0.135, 0.145, times([0.07, 0.08, 0.09], light));
    for (const side of [-1, 1]) part(center + side * 0.098, 0.13, 0.182, 0.024, 0.024, [0.03, 0.03, 0.04]);
    part(center, 0, 0.07, 0.066, 0.104, [0.62, 0.2, 0.13]);
    part(center, 0.012, 0.062, 0.058, 0.09, [0.1, 0.16, 0.19]);
    part(center, 0.066, 0.15, 0.128, 0.132, [0.8, 0.29, 0.17]);
    part(center, 0.128, 0.158, 0.132, 0.126, [0.16, 0.09, 0.08]);
    part(center, 0.092, 0.118, 0.034, 0.034, PAINT);
    for (const side of [-1, 1]) {
      const lamp = center + side * 0.098;
      this.glow(lamp, lift + 0.094);
      this.trapezoid(lamp, lift + 0.084, lift + 0.104, 0.026, 0.026, mix([1, 0.62, 0.36], [1, 0.3, 0.2], this.night));
    }
  }

  glow(center, height) {
    if (this.night === 0) return;
    const [x, y, radius] = [this.x(center), height * this.unit, 0.12 * this.unit];
    const gradient = this.context.createRadialGradient(x, y, 0, x, y, radius);
    gradient.addColorStop(0, css([1, 0.24, 0.14], 0.6 * this.night));
    gradient.addColorStop(1, css([1, 0.24, 0.14], 0));
    this.context.fillStyle = gradient;
    this.context.fillRect(x - radius, y - radius, radius * 2, radius * 2);
  }
}
