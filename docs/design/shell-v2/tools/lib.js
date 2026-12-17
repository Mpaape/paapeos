const { chromium } = require('playwright');
const path = require('path');
const FILE = 'file:///w/index.html';
const errs = [];
async function open(browser, o = {}) {
  const mobile = o.v === 'm';
  const ctx = await browser.newContext({ viewport: mobile ? { width: 390, height: 844 } : { width: 1440, height: 900 }, colorScheme: o.dark ? 'dark' : 'light', deviceScaleFactor: 1, hasTouch: false });
  const page = await ctx.newPage();
  page.on('pageerror', e => errs.push('pageerror: ' + e.message));
  page.on('console', m => { if (m.type() === 'error') errs.push('console: ' + m.text()); });
  page.on('request', r => { if (!/^(file|data|blob):/.test(r.url())) errs.push('REDE: ' + r.url()); });
  const q = new URLSearchParams(Object.assign({ rev: '0', first: '0', clock: '09:41', v: mobile ? 'm' : 'd' }, o.q || {})).toString();
  await page.goto(FILE + '?' + q);
  await page.waitForTimeout(500);
  return page;
}
// espera as animações finitas terminarem: a máquina das capturas desenha devagar
const settleFn = () => Promise.race([Promise.all(document.getAnimations().filter(a => { const t = a.effect && a.effect.getComputedTiming(); return t && t.iterations !== Infinity && a.playState === 'running'; }).map(a => a.finished.catch(() => {}))), new Promise(r => setTimeout(r, 6000))]);
const settle = async (page, ms = 350) => { await page.waitForTimeout(ms); await page.evaluate(settleFn); await page.waitForTimeout(150); await page.evaluate(settleFn); };
const shot = async (page, name, wait = 600) => { await settle(page, wait); await page.waitForTimeout(150); await page.screenshot({ path: path.join('/w/shots', name + '.png') }); console.log('shot', name); };
module.exports = { chromium, open, shot, settle, errs };
