import { METEOR, Scene } from './scene.js';

const DEFAULT_BACK = 300;
const LONGEST = 1800;
const SHORTEST = 15;
const BITRATE_MBPS = 50;
const INTRO_MS = 1800;
const FRAME_MS = 1000 / 30;
const NOTICE_MS = 5000;
const CELL_RATIO = 16 / 9;
const FEWEST_CELLS = 6;
const DEEPEST_STAGE = 0.905;

class Replay {
  constructor() {
    this.root = document.documentElement;
    this.hero = document.querySelector('.hero');
    this.deck = document.querySelector('.player');
    this.range = document.querySelector('#replay-range');
    this.toggle = document.querySelector('#replay-toggle');
    this.save = document.querySelector('#replay-save');
    this.length = document.querySelector('#replay-length');
    this.size = document.querySelector('#replay-size');
    this.notice = document.querySelector('.notice');
    this.scene = new Scene(document.querySelector('.scene'));
    this.strip = new Scene(document.querySelector('.strip'));
    this.stillness = matchMedia('(prefers-reduced-motion: reduce)');
    this.elapsed = 0;
    this.last = 0;
    this.visible = true;
    this.playing = !this.stillness.matches;
    this.introSince = null;
  }

  start() {
    this.root.classList.add('is-live');
    this.range.addEventListener('input', () => this.pull());
    this.range.addEventListener('pointerdown', () => this.stopIntro());
    this.toggle.addEventListener('click', () => this.setPlaying(!this.playing));
    this.save.addEventListener('click', () => this.announce());
    this.stillness.addEventListener('change', () => this.setPlaying(!this.stillness.matches));
    document.addEventListener('visibilitychange', () => this.wake());
    new ResizeObserver(() => this.measure()).observe(this.hero);
    addEventListener('resize', () => this.measure());
    new IntersectionObserver(([entry]) => {
      this.visible = entry.isIntersecting;
      this.wake();
    }).observe(this.hero);
    this.introSince = this.playing ? performance.now() + 500 : null;
    this.setBack(this.playing ? SHORTEST : DEFAULT_BACK);
    this.setPlaying(this.playing);
    this.measure();
  }

  setBack(seconds) {
    this.back = Math.min(LONGEST, Math.max(SHORTEST, seconds));
    const shown = Math.round(this.back / 15) * 15;
    const spoken = this.duration(shown);
    const meteor = Math.abs(this.back - METEOR.at) < METEOR.reach;
    this.range.value = String(-shown);
    this.range.setAttribute('aria-valuetext', `${spoken} atrás${meteor ? ', estrela cadente no céu' : ''}`);
    this.deck.style.setProperty('--at', String((LONGEST - this.back) / (LONGEST - SHORTEST)));
    this.length.textContent = `${Math.floor(shown / 60)}:${String(shown % 60).padStart(2, '0')} guardados`;
    this.size.textContent = `${this.bytes(shown)} a ${BITRATE_MBPS} Mbps`;
  }

  pull() {
    this.stopIntro();
    this.setBack(-Number(this.range.value));
    this.paint();
  }

  stopIntro() {
    this.introSince = null;
  }

  setPlaying(playing) {
    this.playing = playing;
    if (!playing && this.introSince !== null) {
      this.stopIntro();
      this.setBack(DEFAULT_BACK);
    }
    this.toggle.setAttribute('aria-label', playing ? 'Pausar a cena' : 'Tocar a cena');
    this.toggle.querySelector('use').setAttribute('href', playing ? '#icon-pause' : '#icon-play');
    this.wake();
  }

  wake() {
    cancelAnimationFrame(this.frame);
    if (!this.playing || !this.visible || document.hidden) return;
    this.last = performance.now();
    this.frame = requestAnimationFrame((now) => this.tick(now));
  }

  tick(now) {
    this.frame = requestAnimationFrame((next) => this.tick(next));
    const passed = now - this.last;
    if (passed < FRAME_MS - 4) return;
    this.last = now;
    this.elapsed += Math.min(passed, 100) / 1000;
    this.intro(now);
    this.paint();
  }

  intro(now) {
    if (this.introSince === null) return;
    const progress = Math.min(1, Math.max(0, (now - this.introSince) / INTRO_MS));
    const eased = progress < 0.5 ? 4 * progress ** 3 : 1 - (2 - 2 * progress) ** 3 / 2;
    this.setBack(SHORTEST + (DEFAULT_BACK - SHORTEST) * eased);
    if (progress === 1) this.stopIntro();
  }

  measure() {
    const { clientWidth: width, clientHeight: height } = this.scene.canvas;
    const top = this.deck.getBoundingClientRect().top + scrollY;
    const stage = Math.max(300, Math.min(top, height)) / DEEPEST_STAGE;
    this.scene.resize(width, height, stage, Math.min(devicePixelRatio, 1.5));
    this.paint();
    this.paintStrip();
  }

  paint() {
    this.scene.draw(this.elapsed, this.back);
  }

  paintStrip() {
    const { clientWidth: width, clientHeight: height } = this.strip.canvas;
    const ratio = Math.min(devicePixelRatio, 2);
    this.strip.resize(width, height, height, ratio);
    const cells = Math.max(FEWEST_CELLS, Math.round(width / (height * CELL_RATIO)));
    const cell = this.strip.width / cells;
    for (let index = 0; index < cells; index++) {
      const from = LONGEST - (index / cells) * (LONGEST - SHORTEST);
      const to = LONGEST - ((index + 1) / cells) * (LONGEST - SHORTEST);
      const holdsMeteor = from >= METEOR.at && to < METEOR.at;
      this.strip.drawCell(index * cell, cell - ratio, 0, holdsMeteor ? METEOR.at : (from + to) / 2);
    }
  }

  announce() {
    const [text, seconds] = [this.notice.querySelector('.notice-text'), Math.round(this.back / 15) * 15];
    clearTimeout(this.noticeTimer);
    text.textContent = `Replay salvo: ${this.duration(seconds)}`;
    this.notice.dataset.state = 'open';
    this.noticeTimer = setTimeout(() => {
      this.notice.dataset.state = 'closing';
    }, NOTICE_MS);
  }

  duration(seconds) {
    const count = (amount, one, many) => `${amount}\u00a0${amount === 1 ? one : many}`;
    const minutes = count(Math.floor(seconds / 60), 'minuto', 'minutos');
    const rest = count(seconds % 60, 'segundo', 'segundos');
    if (seconds < 60) return rest;
    return seconds % 60 === 0 ? minutes : `${minutes} e ${rest}`;
  }

  bytes(seconds) {
    const megabytes = (seconds * BITRATE_MBPS) / 8;
    if (megabytes < 1000) return `${Math.round(megabytes)}\u00a0MB`;
    return `${(megabytes / 1000).toFixed(1).replace('.', ',')}\u00a0GB`;
  }
}

new Replay().start();
