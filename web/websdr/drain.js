async (page) => {
  // For a manual browser-automation session with tap.js injected (a function
  // of a Playwright `page`). From the command line, scripts/websdr-capture.mjs
  // does the whole capture and saves clips through window.__takeClip instead.
  // Save every clip link on the page that is not on disk yet. Clicks go through
  // element.click() in the page (Playwright's actionability waits time out on
  // these off-screen links), and every clip ever recorded keeps its link, so a
  // failed run can simply be repeated.
  await page.evaluate(() => { while (window.__nextDownload()) {} });
  // relative to the directory Playwright runs in (the repository root)
  const dir = 'data/websdr/';
  const names = await page.evaluate(() => [...document.querySelectorAll('a[id^="dl-"]')].map(a => a.download));
  const saved = [];
  for (const n of names) {
    if (saved.includes(n)) continue;
    const [d] = await Promise.all([
      page.waitForEvent('download', { timeout: 15000 }),
      page.evaluate(n => [...document.querySelectorAll('a[id^="dl-"]')].find(a => a.download === n).click(), n),
    ]);
    await d.saveAs(dir + n);
    saved.push(n);
  }
  return { saved: saved.filter(n => n.endsWith('.wav')), status: await page.evaluate(() => window.__status()) };
}
