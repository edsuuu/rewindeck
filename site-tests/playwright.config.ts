import { defineConfig, devices } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  workers: 1,
  reporter: 'list',
  use: { baseURL: 'http://127.0.0.1:4792' },
  webServer: {
    command: 'python3 -m http.server 4792 --bind 127.0.0.1 --directory ../site',
    url: 'http://127.0.0.1:4792',
    stderr: 'ignore',
  },
  projects: [
    { name: 'chromium', use: { ...devices['Desktop Chrome'] } },
    { name: 'firefox', use: { ...devices['Desktop Firefox'] } },
    { name: 'webkit', use: { ...devices['Desktop Safari'] } },
  ],
});
