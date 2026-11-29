async (page) => {
  const saved = [];
  for (;;) {
    const ids = await page.evaluate(() => window.__nextDownload());
    if (!ids) break;
    for (const id of ids) {
      const [d] = await Promise.all([page.waitForEvent('download'), page.click('#' + id)]);
      const name = d.suggestedFilename();
      await d.saveAs('data/websdr/' + name);
      saved.push(name);
    }
  }
  return { saved: saved.filter(n => n.endsWith('.wav')), status: await page.evaluate(() => window.__status()) };
}
