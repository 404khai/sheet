"use strict";
const button = document.querySelector('button');
const areas = document.querySelector('fieldset');
const viewportArea = document.querySelector('[value=viewport]');
const actionLabel = document.querySelector('button span');
const message = document.querySelector('[role=status]');
const connection = document.querySelector('#connection');
const host = document.querySelector('#host');
const offline = 'Open Sheet on this computer, then try again.';
const changed = 'The tab or viewport changed. Reopen the popup to capture it.';
const maxPageArea = 64_000_000;
const maxPageHeight = 32_000;
const local = { credentials: 'omit', redirect: 'error', cache: 'no-store' };
async function activeTab() {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (!tab?.url || tab.id == null)
        throw Error('Wait for the page to finish loading, then reopen Sheet Web Capture.');
    if (!/^https?:/.test(tab.url))
        throw Error('Open an HTTP or HTTPS webpage to capture it.');
    return { id: tab.id, windowId: tab.windowId, url: tab.url };
}
async function findSheet() {
    for (const port of [4100, 4101]) {
        const address = `http://127.0.0.1:${port}`;
        try {
            const response = await fetch(`${address}/ready`, { ...local, signal: AbortSignal.timeout(1500) });
            if (response.ok && (await response.json())?.ready === true) {
                connection.textContent = port === 4100 ? 'Connected' : 'Sheet Dev';
                connection.className = 'online';
                return address;
            }
        }
        catch {
            continue;
        }
    }
    connection.textContent = 'Offline';
    connection.className = '';
    throw Error(offline);
}
let lastShot = 0;
async function screenshot(windowId) {
    await new Promise(resolve => setTimeout(resolve, Math.max(0, lastShot + 550 - Date.now())));
    lastShot = Date.now();
    return chrome.tabs.captureVisibleTab(windowId, { format: 'png' });
}
async function stitch(page, screen, shoot) {
    const rasters = page.layers.filter(layer => layer.raster);
    const imageArea = rasters.reduce((sum, layer) => sum + layer.width * layer.height, 0);
    const canvas = document.createElement('canvas');
    const context = canvas.getContext('2d');
    let scale = 0;
    let pending = rasters.map(({ x, y, width, height }) => ({ left: x, right: x + width, top: y, bottom: y + height }));
    while (pending.length) {
        const next = pending.reduce((least, area) => Math.min(least, area.top), Infinity);
        const top = !scale && pending.some(area => area.top < screen && (area.bottom <= screen || area.bottom - area.top > screen - 1))
            ? 0 : Math.floor(next);
        message.textContent = `Capturing images… ${Math.round(top / page.height * 100)}%. Keep this popup open.`;
        const shot = await shoot(top);
        const end = shot.top + screen;
        const image = new Image();
        image.src = shot.png;
        await image.decode();
        if (!scale) {
            scale = Math.min(image.width / page.width, Math.sqrt(31e6 / (page.width * page.height)), Math.sqrt(45e6 / imageArea), 32767 / page.height);
            canvas.width = Math.floor(page.width * scale);
            canvas.height = Math.floor(page.height * scale);
            context.globalCompositeOperation = 'destination-over';
        }
        const ratio = image.height / screen;
        let progress = false;
        pending = pending.filter(area => {
            const fits = area.bottom <= end;
            if (area.top < shot.top || area.top >= end || (!fits && area.bottom - area.top <= screen - 1))
                return true;
            const x = Math.floor(area.left * scale), y = Math.floor(area.top * scale);
            const width = Math.ceil(area.right * scale) - x, height = Math.ceil(Math.min(area.bottom, end) * scale) - y;
            context.drawImage(image, x / scale * ratio, (y / scale - shot.top) * ratio, width / scale * ratio, height / scale * ratio, x, y, width, height);
            progress = true;
            area.top = end;
            return !fits;
        });
        if (!progress)
            throw Error(changed);
    }
    let output = canvas;
    let png = output.toDataURL('image/png');
    while (png.length > 24 * 1024 * 1024) {
        const smaller = document.createElement('canvas');
        smaller.width = Math.floor(output.width * .75);
        smaller.height = Math.floor(output.height * .75);
        smaller.getContext('2d').drawImage(output, 0, 0, smaller.width, smaller.height);
        output = smaller;
        png = output.toDataURL('image/png');
    }
    return png.split(',')[1];
}
async function capture(tab, address, fullPage) {
    message.textContent = fullPage ? 'Scrolling through the page… Keep this popup open.' : 'Reading page layers… Keep this popup open.';
    const [injection] = await chrome.scripting.executeScript({ target: { tabId: tab.id }, files: ['capture.js'] })
        .catch(() => { throw Error('Chrome blocked access to this page. Try a regular webpage.'); });
    if (!injection)
        throw Error(changed);
    const target = { tabId: tab.id, documentIds: [injection.documentId] };
    async function run(func, ...args) {
        const [done] = await chrome.scripting.executeScript({ target, func, args })
            .catch(() => { throw Error(changed); });
        return done?.result;
    }
    const view = () => run(() => [innerWidth, innerHeight, scrollX, scrollY]);
    let result;
    try {
        if (fullPage)
            await run(maxHeight => preparePage(maxHeight), maxPageHeight);
        message.textContent = 'Reading page layers… Keep this popup open.';
        const start = await view();
        result = await run((...args) => measurePage(...args), fullPage, true, maxPageArea, maxPageHeight);
        if (!result)
            throw Error('Could not measure this page. Try a smaller window.');
        if ('error' in result)
            throw Error(fullPage ? `${result.error} Or switch to Viewport.` : result.error);
        const unchanged = async (expected) => {
            const now = await view();
            const current = await activeTab();
            if (current.id !== tab.id || current.url !== tab.url || !start || !now || String(now) !== String(expected) ||
                now[0] !== start[0] || now[1] !== start[1])
                throw Error(changed);
            return now;
        };
        const hasImages = result.layers.some(layer => layer.raster);
        if (fullPage && hasImages) {
            result.png = await stitch(result, start[1], async (top) => {
                const shown = await run(async (top) => {
                    await window.showSheetTile?.(top);
                    return [innerWidth, innerHeight, scrollX, scrollY];
                }, top);
                const png = await screenshot(tab.windowId);
                return { png, top: (await unchanged(shown))[3] };
            });
        }
        else {
            if (hasImages)
                result.png = (await screenshot(tab.windowId)).split(',')[1];
            await unchanged(start);
        }
    }
    finally {
        await run(() => {
            window.restoreSheetPage?.();
            window.restoreSheetText?.();
        }).catch(() => { });
    }
    message.textContent = 'Saving to Sheet… Keep this popup open.';
    const body = JSON.stringify(result);
    if (new Blob([body]).size > 32 * 1024 * 1024)
        throw Error('Capture exceeds 32 MiB. Try a smaller window.');
    const response = await fetch(`${address}/api/capture`, {
        ...local, method: 'POST', headers: { 'Content-Type': 'application/json' }, body, signal: AbortSignal.timeout(30000),
    }).catch(() => { throw Error('Lost contact with Sheet. Check Sheet Home before retrying.'); });
    if (response.status === 403) {
        throw Error(`Sheet did not recognize this extension (ID ${chrome.runtime.id}). Update Sheet first. If captures are still refused, reinstall Sheet Web Capture from the Chrome Web Store.`);
    }
    const saved = await response.json().catch(() => null);
    if (!response.ok || typeof saved?.layers !== 'number')
        throw Error(saved?.error || 'Update Sheet and try again.');
    const count = (n, noun) => `${n} ${noun}${n === 1 ? '' : 's'}`;
    return `Saved to Sheet Home · ${count(saved.layers, 'layer')}, ${count(saved.textRuns, 'text run')}, ${count(saved.images, 'image')}.`;
}
function showError(error) {
    message.textContent = error instanceof Error ? error.message : 'Could not capture this page. Try again.';
    document.body.dataset.state = 'error';
    actionLabel.textContent = 'Try again';
}
let currentTab;
async function init() {
    try {
        currentTab = await activeTab();
        host.textContent = new URL(currentTab.url).hostname;
        await findSheet();
    }
    catch (error) {
        showError(error);
    }
    finally {
        button.disabled = areas.disabled = false;
    }
}
button.onclick = async () => {
    button.disabled = areas.disabled = true;
    document.body.dataset.state = 'busy';
    actionLabel.textContent = 'Capturing…';
    try {
        const tab = await activeTab();
        if (currentTab && (tab.id !== currentTab.id || tab.url !== currentTab.url))
            throw Error(changed);
        host.textContent = new URL(tab.url).hostname;
        const address = await findSheet();
        message.textContent = await capture(tab, address, !viewportArea.checked);
        document.body.dataset.state = 'saved';
        actionLabel.textContent = 'Done';
        button.onclick = () => window.close();
    }
    catch (error) {
        showError(error);
    }
    finally {
        button.disabled = areas.disabled = false;
    }
};
function describeArea() {
    delete document.body.dataset.state;
    actionLabel.textContent = 'Capture';
    message.textContent = viewportArea.checked
        ? 'Save what is on screen now as editable layers in a new design.'
        : 'Save the whole page, top to bottom, as editable layers in a new design.';
}
areas.onchange = () => {
    localStorage.area = viewportArea.checked ? 'viewport' : 'full';
    describeArea();
};
viewportArea.checked = localStorage.area === 'viewport';
describeArea();
void init();
