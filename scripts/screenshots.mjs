// Captures every cockpit UI page as PNG screenshots using headless Chrome.
// Usage: start `poc serve` on 127.0.0.1:8910, then `node scripts/screenshots.mjs`.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const BASE = process.env.POC_BASE_URL || 'http://127.0.0.1:8910';
const OUT = path.resolve('docs/screenshots');
const CHROME = process.env.CHROME_PATH || 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const DEBUG_PORT = 9333;
const PASSWORD = 'cockpit-demo-password';

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function authCookie() {
  const headers = { 'content-type': 'application/json' };
  let response = await fetch(`${BASE}/api/auth/setup`, {
    method: 'POST',
    headers,
    body: JSON.stringify({
      operator_id: 'operator-a',
      password: PASSWORD,
      confirm_password: PASSWORD,
    }),
  });
  if (!response.ok) {
    response = await fetch(`${BASE}/api/auth/login`, {
      method: 'POST',
      headers,
      body: JSON.stringify({ operator_id: 'operator-a', password: PASSWORD }),
    });
  }
  if (!response.ok) throw new Error(`auth failed: ${response.status} ${await response.text()}`);
  return response.headers.get('set-cookie').split(';')[0];
}

function makeClient(ws) {
  let nextId = 1;
  const pending = new Map();
  ws.onmessage = (message) => {
    const data = JSON.parse(message.data);
    if (data.id && pending.has(data.id)) {
      const { resolve, reject } = pending.get(data.id);
      pending.delete(data.id);
      if (data.error) reject(new Error(JSON.stringify(data.error)));
      else resolve(data.result);
    }
  };
  return (method, params = {}) =>
    new Promise((resolve, reject) => {
      const id = nextId++;
      pending.set(id, { resolve, reject });
      ws.send(JSON.stringify({ id, method, params }));
    });
}

const CAPTURES = [
  { name: '01-login', hash: '', anonymous: true },
  { name: '02-operations', hash: '#/operations' },
  { name: '03-students', hash: '#/students' },
  { name: '04-projects', hash: '#/projects' },
  { name: '05-project-overview', hash: '#/project/proj-compiler', tab: 'overview' },
  { name: '06-project-requirements', hash: '#/project/proj-compiler', tab: 'requirements' },
  { name: '07-project-repository-github', hash: '#/project/proj-compiler', tab: 'repository' },
  { name: '08-project-pull-requests', hash: '#/project/proj-compiler', tab: 'pulls' },
  { name: '09-project-issues', hash: '#/project/proj-compiler', tab: 'issues' },
  { name: '10-project-repo-links', hash: '#/project/proj-compiler', tab: 'repositories' },
  { name: '11-project-notes', hash: '#/project/proj-compiler', tab: 'notes' },
  { name: '12-project-activity', hash: '#/project/proj-compiler', tab: 'activity' },
  { name: '13-project-workspace', hash: '#/project/proj-compiler', tab: 'workspace' },
  {
    name: '14-project-terminal',
    hash: '#/project/proj-compiler',
    tab: 'terminal',
    click: '[data-action="attach-terminal"]',
    settle: 1800,
  },
  { name: '15-project-settings', hash: '#/project/proj-compiler', tab: 'settings' },
  { name: '16-attention-queue', hash: '#/attention' },
  { name: '17-activity', hash: '#/activity' },
  { name: '18-workspaces', hash: '#/workspaces' },
  { name: '19-automations', hash: '#/automations' },
  { name: '20-settings', hash: '#/settings' },
];

async function main() {
  fs.mkdirSync(OUT, { recursive: true });
  const cookie = await authCookie();
  const token = cookie.split('=')[1];

  // Create a terminal session so the terminal page has real content.
  await fetch(`${BASE}/api/projects/proj-compiler/terminal`, {
    method: 'POST',
    headers: { cookie, 'content-type': 'application/json' },
    body: JSON.stringify({ label: 'demo shell' }),
  }).catch(() => {});

  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'poc-chrome-'));
  const chrome = spawn(
    CHROME,
    [
      '--headless=new',
      `--remote-debugging-port=${DEBUG_PORT}`,
      `--user-data-dir=${profile}`,
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-gpu',
      '--hide-scrollbars',
      '--window-size=1440,1000',
      'about:blank',
    ],
    { stdio: 'ignore' },
  );

  let targets = null;
  for (let attempt = 0; attempt < 80 && !targets; attempt += 1) {
    try {
      const response = await fetch(`http://127.0.0.1:${DEBUG_PORT}/json/list`);
      const list = await response.json();
      if (list.some((target) => target.type === 'page')) targets = list;
    } catch {
      /* chrome not up yet */
    }
    if (!targets) await sleep(250);
  }
  if (!targets) throw new Error('Chrome DevTools endpoint did not start');
  const page = targets.find((target) => target.type === 'page');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = reject;
  });
  const send = makeClient(ws);

  await send('Page.enable');
  await send('Network.enable');
  await send('Runtime.enable');
  await send('Emulation.setDeviceMetricsOverride', {
    width: 1440,
    height: 1000,
    deviceScaleFactor: 1,
    mobile: false,
  });

  for (const [index, capture] of CAPTURES.entries()) {
    if (capture.anonymous) {
      await send('Network.clearBrowserCookies');
    } else {
      await send('Network.setCookie', {
        name: 'poc_session',
        value: token,
        url: BASE,
        httpOnly: true,
        sameSite: 'Strict',
      });
    }
    // A unique query forces a full reload for every capture.
    await send('Page.navigate', { url: `${BASE}/?shot=${index}${capture.hash}` });
    await sleep(1500);
    if (capture.tab) {
      await send('Runtime.evaluate', {
        expression: `document.querySelector('[data-tab="${capture.tab}"]')?.click()`,
      });
      await sleep(1200);
    }
    if (capture.click) {
      await send('Runtime.evaluate', {
        expression: `document.querySelector('${capture.click}')?.click()`,
      });
      await sleep(capture.settle || 1000);
    }
    const overflow = await send('Runtime.evaluate', {
      expression: 'document.documentElement.scrollWidth > window.innerWidth + 1',
      returnByValue: true,
    });
    if (overflow.result && overflow.result.value) {
      console.warn(`  horizontal overflow on ${capture.name}`);
    }
    // Viewport-sized capture: representative of what an operator sees and it
    // avoids the sticky sidebar being cut off in tall full-page shots.
    const shot = await send('Page.captureScreenshot', {
      format: 'png',
      clip: { x: 0, y: 0, width: 1440, height: 1000, scale: 1 },
    });
    fs.writeFileSync(path.join(OUT, `${capture.name}.png`), Buffer.from(shot.data, 'base64'));
    console.log(`captured ${capture.name}`);
  }

  ws.close();
  chrome.kill();
  await sleep(500);
  try {
    fs.rmSync(profile, { recursive: true, force: true });
  } catch {
    /* Chrome may still hold files briefly */
  }
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
