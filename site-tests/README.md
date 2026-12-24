# site-tests

Teste de tela da página em `site/`, no Chromium, no Firefox e no WebKit.

```sh
npm ci
npx playwright install chromium firefox webkit
npm test
```

O Playwright sobe um servidor com `python3 -m http.server` e o fecha no fim.
