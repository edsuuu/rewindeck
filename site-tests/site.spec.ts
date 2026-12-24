import { expect, test, type Page } from '@playwright/test';

const WIDTHS = [320, 375, 768, 1024, 1440, 1920];
const HEIGHTS: Record<number, number> = { 320: 640, 375: 812, 768: 1024, 1024: 768, 1440: 900, 1920: 1080 };

const open = async (page: Page, width = 1440) => {
  await page.setViewportSize({ width, height: HEIGHTS[width] });
  await page.goto('/');
  await page.evaluate(() => document.fonts.ready);
};

const still = async (page: Page, width = 1440) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await open(page, width);
  await expect(page.locator('html')).toHaveClass(/is-live/);
};

const drawing = (page: Page) => page.locator('.scene').evaluate((canvas: HTMLCanvasElement) => canvas.toDataURL());
const range = (page: Page) => page.getByRole('slider', { name: 'Quanto tempo voltar' });

const xOf = async (page: Page, seconds: number) => {
  const box = (await page.locator('.strip').boundingBox())!;
  return { x: box.x + ((1800 - seconds) / 1785) * box.width, y: box.y + box.height / 2 };
};

for (const width of WIDTHS) {
  test(`layout em ${width} px`, async ({ page }) => {
    const problems: string[] = [];
    page.on('console', (message) => ['error', 'warning'].includes(message.type()) && problems.push(message.text()));
    page.on('pageerror', (error) => problems.push(error.message));
    page.on('requestfailed', (request) => problems.push(request.url()));
    page.on('request', (request) => request.url().startsWith('http://127.0.0.1:4792/') || request.url().startsWith('data:') || problems.push(request.url()));
    await still(page, width);

    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);

    const broken = await page.evaluate(async () => {
      const failures: string[] = [];
      for (const image of document.images) {
        image.loading = 'eager';
        await image.decode().catch(() => failures.push(image.src));
        const [real, given] = [image.naturalWidth / image.naturalHeight, image.clientWidth / image.clientHeight];
        if (Math.abs(real - given) > 0.02) failures.push(`${image.currentSrc}: ${real} x ${given}`);
      }
      return failures;
    });
    expect(broken).toEqual([]);

    const cut = await page.evaluate(() => {
      const failures: string[] = [];
      const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      while (walker.nextNode()) {
        const parent = walker.currentNode.parentElement!;
        if (!walker.currentNode.textContent!.trim() || parent.closest('.notice, .skip, script')) continue;
        const limits = document.createRange();
        limits.selectNodeContents(walker.currentNode);
        const scroller = parent.closest('pre');
        for (const box of limits.getClientRects()) {
          if (!scroller && (box.left < 0 || box.right > innerWidth + 0.5)) failures.push(`fora da tela: ${walker.currentNode.textContent}`);
        }
        const holder = parent.closest('.button, .tile, kbd, .player-time') ?? parent;
        if (!scroller && holder.scrollWidth > holder.clientWidth + 1 && getComputedStyle(holder).display !== 'inline') failures.push(`cortado: ${walker.currentNode.textContent}`);
      }
      return failures;
    });
    expect(cut).toEqual([]);

    const covered = await page.evaluate(() => {
      const failures: string[] = [];
      for (const element of document.querySelectorAll('h1, h2, h3, p, dt, dd, li, figcaption, .button, kbd, .timeline-marks span')) {
        if (element.closest('.notice')) continue;
        element.scrollIntoView({ block: 'center', behavior: 'instant' });
        const box = element.getBoundingClientRect();
        if (box.width === 0) continue;
        const top = document.elementFromPoint(box.left + Math.min(box.width / 2, 40), box.top + Math.min(box.height / 2, 14));
        if (!top || !(element.contains(top) || top.contains(element))) failures.push(`${element.textContent} sob ${top?.className}`);
      }
      return failures;
    });
    expect(covered).toEqual([]);

    const marks = await page.locator('.timeline-marks span').evaluateAll((all) => all.map((mark) => mark.getBoundingClientRect()).map(({ left, right }) => [left, right]));
    marks.slice(1).forEach(([left], index) => expect(left).toBeGreaterThan(marks[index][1]));

    const small = await page.locator('a:not(.skip), button, input').evaluateAll((all) =>
      all.filter((target) => !target.closest('.panel p')).map((target) => ({ name: target.textContent || target.id || target.className, box: target.getBoundingClientRect() }))
        .filter(({ box }) => box.width < 24 || box.height < 24).map(({ name }) => name));
    expect(small).toEqual([]);
    expect(problems).toEqual([]);
  });

  test(`foco pelo teclado em ${width} px`, async ({ page, browserName }) => {
    await still(page, width);
    const key = browserName === 'webkit' ? 'Alt+Tab' : 'Tab';
    const total = await page.locator('a, button, input, pre').count();
    const seen = new Set<string>();
    for (let step = 0; step < total; step++) {
      await page.keyboard.press(key);
      const focus = await page.evaluate(() => {
        const element = document.activeElement!;
        const box = element.getBoundingClientRect();
        const style = getComputedStyle(element);
        const bar = element.closest('.bar, .skip') ? 0 : document.querySelector('.bar')!.getBoundingClientRect().bottom;
        return {
          name: `${element.tagName} ${element.id || element.textContent || element.getAttribute('aria-label')}`,
          ring: style.outlineStyle !== 'none' && parseFloat(style.outlineWidth) >= 2,
          inside: box.bottom > bar && box.top < innerHeight && box.left >= 0 && box.right <= innerWidth + 0.5,
        };
      });
      expect(focus, focus.name).toMatchObject({ ring: true, inside: true });
      seen.add(focus.name);
    }
    expect(seen.size).toBeGreaterThanOrEqual(total - 1);
  });
}

test('links internos e arquivos existem', async ({ page, request }) => {
  await open(page);
  const links = await page.locator('a[href^="#"]').evaluateAll((all) => all.map((link) => link.getAttribute('href')!));
  expect(links.length).toBeGreaterThan(0);
  for (const link of links) await expect(page.locator(link)).toHaveCount(1);
  const files = await page.locator('link[href], img[src], source[srcset], script[src]').evaluateAll((all) =>
    all.map((item) => (item.getAttribute('href') ?? item.getAttribute('src') ?? item.getAttribute('srcset'))!));
  for (const file of files) expect((await request.get(file)).status(), file).toBe(200);
});

test('o mouse puxa o replay, a cena muda e volta igual', async ({ page }) => {
  await still(page);
  const now = await drawing(page);
  const [from, to] = [await xOf(page, 300), await xOf(page, 1440)];
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move((from.x + to.x) / 2, to.y, { steps: 4 });
  const halfway = await drawing(page);
  await page.mouse.move(to.x, to.y, { steps: 4 });
  await page.mouse.up();
  const back = -Number(await range(page).inputValue());
  expect(Math.abs(back - 1440)).toBeLessThanOrEqual(30);
  expect(new Set([now, halfway, await drawing(page)]).size).toBe(3);
  await expect(range(page)).toHaveAttribute('aria-valuetext', /estrela cadente/);
  await range(page).fill('-300');
  expect(await drawing(page)).toBe(now);
});

test('o teclado puxa o replay e Salvar mostra o aviso', async ({ page }) => {
  await still(page);
  await range(page).focus();
  await page.keyboard.press('ArrowLeft');
  await expect(range(page)).toHaveValue('-315');
  await expect(page.locator('#replay-length')).toHaveText('5:15 guardados');
  await page.keyboard.press('Home');
  await expect(page.locator('#replay-length')).toHaveText('30:00 guardados');
  await expect(page.locator('#replay-size')).toHaveText(/^11,3\sGB a 50 Mbps$/);
  await page.keyboard.press('End');
  await expect(page.locator('#replay-length')).toHaveText('0:15 guardados');
  await page.keyboard.press('ArrowLeft');
  await page.keyboard.press('ArrowLeft');
  await page.keyboard.press('ArrowLeft');
  await page.keyboard.press('ArrowLeft');
  await page.getByRole('button', { name: 'Salvar' }).press('Enter');
  const notice = page.getByRole('status');
  await expect(notice.locator('.notice-text')).toHaveText(/^Replay salvo: 1\sminuto e 15\ssegundos$/);
  await expect(notice.locator('.notice-text')).toHaveCSS('opacity', '1');
  const box = (await notice.locator('.notice-strip').boundingBox())!;
  expect([box.width, box.height, box.x + box.width]).toEqual([300, 90, 1440]);
  await expect(notice).toHaveAttribute('data-state', 'closing', { timeout: 7000 });
});

test('o toque puxa o replay e Salvar funciona', async ({ browser, browserName }) => {
  const context = await browser.newContext({ hasTouch: true, reducedMotion: 'reduce', viewport: { width: 375, height: 812 } });
  const page = await context.newPage();
  await page.goto('/');
  const before = await drawing(page);
  const target = await xOf(page, 1200);
  if (browserName === 'chromium') {
    const start = await xOf(page, 300);
    const session = await context.newCDPSession(page);
    const touch = (type: 'touchStart' | 'touchMove' | 'touchEnd', points: { x: number; y: number }[]) => session.send('Input.dispatchTouchEvent', { type, touchPoints: points });
    await touch('touchStart', [start]);
    for (let step = 1; step <= 6; step++) await touch('touchMove', [{ x: start.x + ((target.x - start.x) * step) / 6, y: start.y }]);
    await touch('touchEnd', []);
  } else {
    await page.touchscreen.tap(target.x, target.y);
  }
  expect(Math.abs(-Number(await range(page).inputValue()) - 1200)).toBeLessThanOrEqual(60);
  expect(await drawing(page)).not.toBe(before);
  await page.getByRole('button', { name: 'Salvar' }).tap();
  await expect(page.getByRole('status')).toContainText('Replay salvo:');
  await context.close();
});

test('com movimento, a cena anda, volta 5 minutos na abertura e pausa no botão', async ({ page }) => {
  await open(page);
  await expect(range(page)).toHaveValue('-300', { timeout: 8000 });
  const first = await drawing(page);
  await expect.poll(() => drawing(page)).not.toBe(first);
  await page.getByRole('button', { name: 'Pausar a cena' }).click();
  const paused = await drawing(page);
  await page.waitForTimeout(300);
  expect(await drawing(page)).toBe(paused);
  await expect(page.getByRole('button', { name: 'Tocar a cena' })).toBeVisible();
});

test('com movimento reduzido, a cena fica parada', async ({ page }) => {
  await still(page);
  await expect(range(page)).toHaveValue('-300');
  const first = await drawing(page);
  await page.waitForTimeout(400);
  expect(await drawing(page)).toBe(first);
  expect(await page.locator('.notice-strip').evaluate((strip) => getComputedStyle(strip).transitionDuration)).toBe('0s');
});

test('sem JavaScript a página continua legível', async ({ browser }) => {
  const context = await browser.newContext({ javaScriptEnabled: false, viewport: { width: 375, height: 812 } });
  const page = await context.newPage();
  await page.goto('/');
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
  for (const heading of await page.getByRole('heading', { level: 2 }).all()) await expect(heading).toBeVisible();
  await expect(page.locator('.player')).toBeHidden();
  expect(await page.locator('.scene').evaluate((scene) => getComputedStyle(scene).backgroundImage)).toContain('scene.webp');
  await context.close();
});

test('todo texto sobre cor lisa tem contraste AA', async ({ page }) => {
  await still(page);
  await page.getByRole('button', { name: 'Salvar' }).click();
  const weak = await page.evaluate(() => {
    const numbers = (color: string) => color.match(/[\d.]+/g)!.map(Number);
    const linear = (value: number) => (value <= 10.31 ? value / 3294.6 : ((value / 255 + 0.055) / 1.055) ** 2.4);
    const light = ([red, green, blue]: number[]) => 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue) + 0.05;
    const failures: string[] = [];
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      const parent = walker.currentNode.parentElement!;
      if (!walker.currentNode.textContent!.trim() || (parent.closest('.pitch') && !parent.closest('.button'))) continue;
      const layers: number[][] = [];
      for (let element: Element = parent; element !== document.documentElement; element = element.parentElement!) {
        layers.unshift(numbers(getComputedStyle(element).backgroundColor));
        if ((layers[0][3] ?? 1) === 1) break;
      }
      // O que é meio transparente fica sobre a cena: branco é o pior caso.
      const back = layers.reduce((under, [red, green, blue, alpha = 1]) => [red, green, blue].map((value, index) => value * alpha + under[index] * (1 - alpha)), [255, 255, 255]);
      const [dark, bright] = [light(back), light(numbers(getComputedStyle(parent).color))].sort((one, other) => one - other);
      if (bright / dark < 4.5) failures.push(`${(bright / dark).toFixed(2)}: ${walker.currentNode.textContent}`);
    }
    return failures;
  });
  expect(weak).toEqual([]);
});

test('o texto da primeira dobra tem contraste AA na cena mais clara', async ({ page }) => {
  for (const width of [375, 1440]) {
    await still(page, width);
    await range(page).fill('-15');
    await page.addStyleTag({ content: '.pitch * { visibility: hidden !important; }' });
    const shot = (await page.screenshot()).toString('base64');
    const lowest = await page.evaluate(async (source) => {
      const image = new Image();
      image.src = `data:image/png;base64,${source}`;
      await image.decode();
      const canvas = document.createElement('canvas');
      [canvas.width, canvas.height] = [image.width, image.height];
      const context = canvas.getContext('2d')!;
      context.drawImage(image, 0, 0);
      const linear = (value: number) => (value <= 10.31 ? value / 3294.6 : ((value / 255 + 0.055) / 1.055) ** 2.4);
      const light = ([red, green, blue]: number[]) => 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue) + 0.05;
      let worst = 21;
      for (const element of document.querySelectorAll('.pitch h1, .pitch p')) {
        const limits = document.createRange();
        limits.selectNodeContents(element);
        const text = light(getComputedStyle(element).color.match(/[\d.]+/g)!.map(Number));
        for (const box of limits.getClientRects()) {
          const { data } = context.getImageData(box.left, box.top, Math.max(box.width, 1), Math.max(box.height, 1));
          for (let index = 0; index < data.length; index += 16) {
            const back = light([data[index], data[index + 1], data[index + 2]]);
            worst = Math.min(worst, Math.max(text, back) / Math.min(text, back));
          }
        }
      }
      return worst;
    }, shot);
    expect(lowest, `${width} px`).toBeGreaterThanOrEqual(4.5);
  }
});
