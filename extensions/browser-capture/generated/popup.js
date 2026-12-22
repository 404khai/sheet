"use strict";
const button = document.querySelector('button');
const actionLabel = document.querySelector('button span');
const message = document.querySelector('[role=status]');
const connection = document.querySelector('#connection');
const host = document.querySelector('#host');
const offline = 'Open Sheet on this computer, then try again.';
const changed = 'The tab or viewport changed. Reopen the popup to capture it.';
const local = { credentials: 'omit', redirect: 'error', cache: 'no-store' };
async function activeTab() {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (!tab?.url || tab.id == null)
        throw Error('Wait for the page to finish loading, then reopen Capture to Sheet.');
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
async function capture(tab, address) {
    message.textContent = 'Reading page layers… Keep this popup open.';
    const [injection] = await chrome.scripting.executeScript({ target: { tabId: tab.id }, func: measurePage, args: [false, true] })
        .catch(() => { throw Error('Chrome blocked access to this page. Try a regular webpage.'); });
    const result = injection?.result;
    if (!result)
        throw Error('Could not measure this page. Try a smaller window.');
    if ('error' in result)
        throw Error(result.error);
    let check;
    try {
        if (result.layers.some(layer => layer.raster)) {
            const data = await chrome.tabs.captureVisibleTab(tab.windowId, { format: 'png' });
            result.png = data.split(',')[1];
        }
    }
    finally {
        ;
        [check] = await chrome.scripting.executeScript({
            target: { tabId: tab.id, documentIds: [injection.documentId] },
            func: () => {
                window.restoreSheetText?.();
                return [innerWidth, innerHeight, scrollX, scrollY];
            },
        }).catch(() => { throw Error(changed); });
    }
    const current = await activeTab();
    if (current.id !== tab.id || current.url !== tab.url)
        throw Error(changed);
    const [width, height, x, y] = check?.result ?? [];
    if (width !== result.width || height !== result.height || x !== result.scrollX || y !== result.scrollY)
        throw Error(changed);
    message.textContent = 'Saving to Sheet… Keep this popup open.';
    const body = JSON.stringify(result);
    if (new Blob([body]).size > 32 * 1024 * 1024)
        throw Error('Capture exceeds 32 MiB. Try a smaller window.');
    const response = await fetch(`${address}/api/capture`, {
        ...local, method: 'POST', headers: { 'Content-Type': 'application/json' }, body, signal: AbortSignal.timeout(30000),
    }).catch(() => { throw Error('Lost contact with Sheet. Check Sheet Home before retrying.'); });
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
        button.disabled = false;
    }
}
button.onclick = async () => {
    button.disabled = true;
    document.body.dataset.state = 'busy';
    actionLabel.textContent = 'Capturing…';
    try {
        const tab = await activeTab();
        if (currentTab && (tab.id !== currentTab.id || tab.url !== currentTab.url))
            throw Error(changed);
        host.textContent = new URL(tab.url).hostname;
        const address = await findSheet();
        message.textContent = await capture(tab, address);
        document.body.dataset.state = 'saved';
        actionLabel.textContent = 'Done';
        button.onclick = () => window.close();
    }
    catch (error) {
        showError(error);
    }
    finally {
        button.disabled = false;
    }
};
void init();
