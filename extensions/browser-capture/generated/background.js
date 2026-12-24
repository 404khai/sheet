"use strict";
const offline = 'Open Sheet on this computer, then try again.';
const changed = 'The tab or its size changed. Stay on the tab until it is saved.';
const maxPageArea = 64_000_000;
const maxPageHeight = 32_000;
const local = { credentials: 'omit', redirect: 'error', cache: 'no-store' };
class Cancelled extends Error {
}
let running;
async function findSheet() {
    for (const port of [4100, 4101]) {
        const address = `http://127.0.0.1:${port}`;
        try {
            const response = await fetch(`${address}/ready`, { ...local, signal: AbortSignal.timeout(1500) });
            if (response.ok && (await response.json())?.ready === true)
                return address;
        }
        catch {
            continue;
        }
    }
    throw Error(offline);
}
let lastShot = 0;
async function screenshot(tab) {
    await new Promise(resolve => setTimeout(resolve, Math.max(0, lastShot + 550 - Date.now())));
    let switched = false;
    const watch = ({ windowId }) => { switched ||= windowId === tab.windowId; };
    chrome.tabs.onActivated.addListener(watch);
    try {
        const [current] = await chrome.tabs.query({ active: true, windowId: tab.windowId });
        if (current?.id !== tab.id)
            throw Error(changed);
        const shoot = () => {
            lastShot = Date.now();
            return chrome.tabs.captureVisibleTab(tab.windowId, { format: 'png' });
        };
        const url = await shoot().catch(async (error) => {
            if (!/quota/i.test(String(error)))
                throw error;
            await new Promise(resolve => setTimeout(resolve, 1000));
            return shoot();
        });
        if (switched)
            throw Error(changed);
        return await (await fetch(url)).blob();
    }
    finally {
        chrome.tabs.onActivated.removeListener(watch);
    }
}
async function encode(blob) {
    const bytes = new Uint8Array(await blob.arrayBuffer());
    let text = '';
    for (let i = 0; i < bytes.length; i += 32768)
        text += String.fromCharCode(...bytes.subarray(i, i + 32768));
    return btoa(text);
}
async function stitch(page, screen, shoot) {
    const rasters = page.layers.filter(layer => layer.raster);
    const imageArea = rasters.reduce((sum, layer) => sum + layer.width * layer.height, 0);
    let canvas;
    let context;
    let scale = 0;
    let pending = rasters.map(({ x, y, width, height }) => ({ left: x, right: x + width, top: y + page.top, bottom: y + page.top + height }));
    while (pending.length) {
        const next = pending.reduce((least, area) => Math.min(least, area.top), Infinity);
        const top = !scale && pending.some(area => area.top < screen && (area.bottom <= screen || area.bottom - area.top > screen - 1))
            ? 0 : Math.floor(next);
        const shot = await shoot(top);
        const end = shot.top + screen;
        const image = await createImageBitmap(shot.png);
        const ratio = image.height / screen;
        if (!canvas) {
            scale = Math.min(ratio, Math.sqrt(31e6 / (page.width * page.height)), Math.sqrt(45e6 / imageArea), 32767 / page.height);
            canvas = new OffscreenCanvas(Math.max(1, Math.floor(page.width * scale)), Math.max(1, Math.floor(page.height * scale)));
            context = canvas.getContext('2d');
            context.globalCompositeOperation = 'destination-over';
        }
        let progress = false;
        pending = pending.filter(area => {
            const fits = area.bottom <= end + 1;
            if (area.top < shot.top || area.top >= end || (!fits && area.bottom - area.top <= screen - 1))
                return true;
            const x = Math.floor(area.left * scale), y = Math.floor((area.top - page.top) * scale);
            const width = Math.ceil(area.right * scale) - x, height = Math.ceil((Math.min(area.bottom, end) - page.top) * scale) - y;
            context.drawImage(image, (x / scale + page.left - shot.left) * ratio, (y / scale + page.top - shot.top) * ratio, width / scale * ratio, height / scale * ratio, x, y, width, height);
            progress = true;
            area.top = end;
            return !fits;
        });
        image.close();
        if (!progress)
            throw Error(changed);
    }
    let output = canvas;
    let png = await output.convertToBlob({ type: 'image/png' });
    while (png.size > 18 * 1024 * 1024) {
        const smaller = new OffscreenCanvas(Math.floor(output.width * .75), Math.floor(output.height * .75));
        smaller.getContext('2d').drawImage(output, 0, 0, smaller.width, smaller.height);
        output = smaller;
        png = await output.convertToBlob({ type: 'image/png' });
    }
    return encode(png);
}
async function capture(tab, documentId, area, job) {
    const target = { tabId: tab.id, documentIds: [documentId] };
    async function run(func, ...args) {
        if (job.cancelled)
            throw new Cancelled();
        const [done] = await chrome.scripting.executeScript({ target, func, args })
            .catch(() => { throw Error(changed); });
        if (job.cancelled)
            throw new Cancelled();
        return done?.result;
    }
    const say = (message) => run(message => window.sheetPanel?.busy(message), message);
    const view = () => run(() => [innerWidth, innerHeight, scrollX, scrollY]);
    const address = await findSheet();
    let result;
    try {
        const extent = area === 'viewport' ? null : await run(area => {
            if (area === 'page')
                return [0, Infinity];
            const r = window.sheetPanel?.picked?.getBoundingClientRect();
            return !r || (r.top >= 0 && r.bottom <= innerHeight) ? null : [r.top + scrollY, r.bottom + scrollY];
        }, area);
        if (extent) {
            await say('Loading the page');
            await run((height, from, to) => preparePage(height, from, to ?? Infinity), maxPageHeight, extent[0], extent[1] ?? null);
        }
        const start = await view();
        result = await run((...args) => measurePage(...args), area === 'page', true, maxPageArea, maxPageHeight, area === 'element');
        if (!result)
            throw Error('Could not read this page. Try a smaller window.');
        if ('error' in result)
            throw Error(result.error);
        const masked = await run(() => !!window.restoreSheetText);
        const unchanged = async (expected) => {
            const now = await view();
            const [current] = await chrome.tabs.query({ active: true, windowId: tab.windowId });
            if (current?.id !== tab.id || current.url !== tab.url || !start || !now || String(now) !== String(expected) ||
                now[0] !== start[0] || now[1] !== start[1])
                throw Error(changed);
            if (masked && !await run(() => !!window.restoreSheetText))
                throw Error(changed);
            return now;
        };
        if (result.layers.some(layer => layer.raster)) {
            const page = result;
            await run(() => window.sheetPanel?.show(false));
            if (area === 'viewport') {
                result.png = await encode(await screenshot(tab));
                await unchanged(start);
            }
            else {
                result.png = await stitch(result, start[1], async (top) => {
                    if (extent) {
                        const done = Math.max(0, Math.min(99, Math.round((top - page.top) / page.height * 100)));
                        void chrome.action.setBadgeText({ tabId: tab.id, text: `${done}%` });
                    }
                    const shown = extent ? await run(async (top) => {
                        await window.showSheetTile?.(top);
                        return [innerWidth, innerHeight, scrollX, scrollY];
                    }, top) : start;
                    const png = await screenshot(tab);
                    const now = await unchanged(shown);
                    return { png, left: now[2], top: now[3] };
                });
            }
        }
        else
            await unchanged(start);
    }
    finally {
        void chrome.action.setBadgeText({ tabId: tab.id, text: '' });
        await chrome.scripting.executeScript({ target, func: () => {
                window.restoreSheetPage?.();
                window.restoreSheetText?.();
                void window.sheetPanel?.show(true);
            } }).catch(() => { });
    }
    if (job.cancelled)
        throw new Cancelled();
    const body = JSON.stringify(result);
    if (new Blob([body]).size > 32 * 1024 * 1024)
        throw Error('This is too large to save. Pick a smaller part of the page.');
    job.sent = true;
    const response = await fetch(`${address}/api/capture${area === 'element' ? '?into=open' : ''}`, {
        ...local, method: 'POST', headers: { 'Content-Type': 'application/json' }, body, signal: AbortSignal.timeout(29000),
    }).catch(() => { throw Error('Lost contact with Sheet. Check whether it was saved before trying again.'); });
    if (response.status === 403) {
        throw Error(`Sheet did not recognize this extension (ID ${chrome.runtime.id}). Update Sheet first. If captures are still refused, reinstall Sheet Web Capture from the Chrome Web Store.`);
    }
    const saved = await response.json().catch(() => null);
    if (!response.ok || typeof saved?.layers !== 'number')
        throw Error(saved?.error || 'Update Sheet and try again.');
    return typeof saved.addedTo === 'string' ? `Added to ${saved.addedTo}` : 'Saved as a new design in Sheet';
}
async function load(tabId) {
    const deadline = Date.now() + 500;
    while (true) {
        try {
            return await chrome.scripting.executeScript({ target: { tabId }, files: ['capture.js', 'picker.js'] });
        }
        catch (error) {
            if (Date.now() > deadline || !/cannot access contents/i.test(String(error)))
                throw error;
            await new Promise(resolve => setTimeout(resolve, 20));
        }
    }
}
chrome.action.onClicked.addListener(async (tab) => {
    if (tab.id == null || running?.tab === tab.id)
        return;
    try {
        await load(tab.id);
        await chrome.scripting.executeScript({ target: { tabId: tab.id }, func: () => openPicker() });
    }
    catch {
        await chrome.action.setPopup({ tabId: tab.id, popup: 'blocked.html' });
        await chrome.action.openPopup({ windowId: tab.windowId }).catch(() => { });
        await chrome.action.setPopup({ tabId: tab.id, popup: '' });
    }
});
chrome.runtime.onMessage.addListener(async (message, sender) => {
    const { tab, documentId } = sender;
    if (tab?.id == null || !tab.url || !documentId)
        return;
    if (message.cancel) {
        if (running?.tab !== tab.id)
            return;
        running.cancelled = true;
        await chrome.scripting.executeScript({ target: { tabId: tab.id, documentIds: [documentId] }, func: () => window.restoreSheetPage?.() }).catch(() => { });
        return;
    }
    if (!message.capture)
        return;
    const answer = (outcome, text, sent = false) => chrome.scripting.executeScript({
        target: { tabId: tab.id, documentIds: [documentId] },
        func: (outcome, text, sent) => {
            if (window.sheetPanel)
                window.sheetPanel[outcome](text);
            else if (sent)
                window.sheetLastSave = text;
        },
        args: [outcome, text, sent],
    }).catch(() => { });
    if (running)
        return void answer('fail', 'Another tab is being saved. Try again when it is done.');
    const job = running = { tab: tab.id, cancelled: false, sent: false };
    try {
        const saved = await capture({ id: tab.id, windowId: tab.windowId, url: tab.url }, documentId, message.capture, job);
        await answer('done', saved, job.sent);
    }
    catch (error) {
        if (!(error instanceof Cancelled))
            await answer('fail', error instanceof Error ? error.message : 'Could not save this page. Try again.', job.sent);
    }
    finally {
        running = undefined;
    }
});
