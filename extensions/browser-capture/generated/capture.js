"use strict";
async function preparePage(maxHeight, from = 0, to = Infinity) {
    window.restoreSheetPage?.();
    const { scrollX, scrollY } = window;
    const marker = `data-sheet-capture-${crypto.getRandomValues(new Uint32Array(2)).join('-')}`;
    const marked = new Set();
    const roots = new Set();
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(`
    html, body { scroll-snap-type: none !important }
    [${marker}=sticky] { inset: auto !important; transition: none !important }
    [${marker}=fixed] { opacity: 0 !important; transition: none !important }`);
    const pause = (ms) => new Promise(resolve => setTimeout(resolve, ms));
    const frames = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    const go = (left, top) => window.scrollTo({ left, top, behavior: 'instant' });
    const pageHeight = () => document.documentElement.scrollHeight;
    const parentOf = (el) => el.assignedSlot || el.parentElement || el.getRootNode().host;
    function pinnedToViewport(el, position) {
        for (let up = parentOf(el); up; up = parentOf(up)) {
            const s = getComputedStyle(up);
            const root = up === document.body || up === document.documentElement;
            if (position === 'sticky' ? !root && /auto|scroll|hidden/.test(s.overflow)
                : s.transform !== 'none' || s.filter !== 'none' || s.perspective !== 'none' || /layout|paint|strict|content/.test(s.contain))
                return false;
        }
        return true;
    }
    function pin(position, root = document) {
        if (!roots.has(root)) {
            roots.add(root);
            root.adoptedStyleSheets.push(sheet);
        }
        for (const el of root.querySelectorAll('*')) {
            if (el === window.sheetPanel?.host)
                continue;
            if (el.shadowRoot)
                pin(position, el.shadowRoot);
            if (getComputedStyle(el).position === position && !marked.has(el) && pinnedToViewport(el, position)) {
                marked.add(el);
                el.setAttribute(marker, position);
            }
        }
    }
    const hold = (event) => { if (event.target === document)
        event.stopImmediatePropagation(); };
    let timer;
    let stopped = false;
    const keepAlive = () => {
        clearTimeout(timer);
        if (stopped)
            return;
        timer = setTimeout(() => window.restoreSheetPage?.(), 8000);
    };
    window.restoreSheetPage = () => {
        stopped = true;
        clearTimeout(timer);
        window.restoreSheetText?.();
        removeEventListener('scroll', hold, true);
        for (const el of marked)
            el.removeAttribute(marker);
        for (const root of roots)
            root.adoptedStyleSheets = root.adoptedStyleSheets.filter(s => s !== sheet);
        go(scrollX, scrollY);
        document.dispatchEvent(new Event('scroll', { bubbles: true }));
        delete window.restoreSheetPage;
        delete window.showSheetTile;
    };
    window.showSheetTile = async (top) => {
        keepAlive();
        go(0, top);
        await frames();
        if (top > 0) {
            pin('fixed');
            await frames();
        }
    };
    keepAlive();
    const end = Math.min(maxHeight, to, pageHeight() + 10 * innerHeight);
    for (let top = Math.max(0, from - innerHeight); top < Math.min(end, pageHeight()); top += innerHeight) {
        keepAlive();
        go(0, top);
        await pause(120);
        if (stopped)
            return;
    }
    go(0, 0);
    keepAlive();
    pin('sticky');
    const loading = [...document.images].filter(image => !image.complete);
    const settling = document.getAnimations().filter(a => a.playState === 'running' && a.effect?.getComputedTiming().endTime !== Infinity);
    await Promise.race([
        Promise.allSettled([...loading.map(image => image.decode()), ...settling.map(a => a.finished)]),
        pause(3000),
    ]);
    if (stopped)
        return;
    await pause(300);
    if (stopped)
        return;
    sheet.insertRule('*, ::before, ::after { animation-play-state: paused !important }');
    if (stopped)
        return;
    addEventListener('scroll', hold, true);
    keepAlive();
}
async function placeFixedBackgrounds() {
    const root = document.documentElement;
    const deadline = new Promise(resolve => setTimeout(resolve, 1500));
    await Promise.all([...document.querySelectorAll('body *')].map(async (el) => {
        const s = getComputedStyle(el);
        if (!s.backgroundAttachment.includes('fixed') || !s.backgroundImage.includes('url('))
            return;
        const shown = el.getBoundingClientRect();
        if (!shown.width || !shown.height || !el.checkVisibility({ opacityProperty: true, visibilityProperty: true }))
            return;
        const { backgroundImage, backgroundSize: fit, backgroundPosition } = s;
        const url = /^url\("(.*)"\)$/.exec(backgroundImage)?.[1];
        const position = backgroundPosition.split(' ');
        if (!url || (fit !== 'cover' && fit !== 'contain') || position.length !== 2) {
            if (shown.top + scrollY >= innerHeight)
                el.style.setProperty('background-attachment', 'scroll', 'important');
            return;
        }
        const image = new Image();
        image.src = url;
        await Promise.race([image.decode().catch(() => { }), deadline]);
        if (!image.naturalWidth || !image.naturalHeight)
            return;
        const scale = (fit === 'cover' ? Math.max : Math.min)(root.clientWidth / image.naturalWidth, innerHeight / image.naturalHeight);
        const size = [image.naturalWidth * scale, image.naturalHeight * scale];
        const box = el.getBoundingClientRect();
        const top = box.top + scrollY;
        const scroll = top < innerHeight ? 0
            : Math.max(0, Math.min(root.scrollHeight - innerHeight, top - (innerHeight - box.height) / 2));
        const corner = [box.left + el.clientLeft, top - scroll + el.clientTop];
        const offset = [root.clientWidth, innerHeight].map((screen, axis) => {
            const value = parseFloat(position[axis]);
            return (position[axis].endsWith('%') ? (screen - size[axis]) * value / 100 : value) - corner[axis];
        });
        el.style.setProperty('background-attachment', 'scroll', 'important');
        el.style.setProperty('background-origin', 'padding-box', 'important');
        el.style.setProperty('background-size', `${size[0]}px ${size[1]}px`, 'important');
        el.style.setProperty('background-position', `${offset[0]}px ${offset[1]}px`, 'important');
    }));
}
async function measurePage(fullPage = false, preparePixels = false, maxArea = 16000000, maxHeight = 16000, pickedOnly = false) {
    window.restoreSheetText?.();
    await Promise.race([document.fonts.ready, new Promise(resolve => setTimeout(resolve, 1500))]);
    const { scrollX, scrollY } = window;
    const picked = pickedOnly ? window.sheetPanel?.picked : null;
    if (pickedOnly && !picked?.isConnected)
        return { error: 'That part of the page is gone. Pick it again.' };
    const frame = picked ? pickedArea(picked) : new DOMRect(0, 0, innerWidth, fullPage ? Math.max(innerHeight, document.documentElement.scrollHeight) : innerHeight);
    const { width, height } = frame;
    if (width <= 0 || height <= 0)
        return { error: 'Nothing shows there. Pick something else.' };
    if (width * height > maxArea || height > maxHeight)
        return { error: 'Page too large. Try a smaller viewport.' };
    let layers = [];
    let placed = [];
    let marks = [];
    const faded = new Map();
    const everywhere = { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 };
    const roots = [document];
    const range = document.createRange();
    const pen = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
    const inherited = new Map();
    const within = (i, ancestor) => {
        for (let up = i; up !== null; up = layers[up].parent)
            if (up === ancestor)
                return true;
        return false;
    };
    let sequence = 0;
    const intersects = (a, b) => a.right > b.left && a.bottom > b.top && a.left < b.right && a.top < b.bottom;
    const overlap = (a, b) => ({
        left: Math.max(a.left, b.left),
        top: Math.max(a.top, b.top),
        right: Math.min(a.right, b.right),
        bottom: Math.min(a.bottom, b.bottom),
    });
    const empty = (a) => a.left >= a.right || a.top >= a.bottom;
    const rectOf = (a) => new DOMRect(a.left, a.top, a.right - a.left, a.bottom - a.top);
    const px = (value) => parseFloat(value) || 0;
    const label = (value, length) => value.slice(0, length).replace(/[\uD800-\uDBFF]$/, '');
    function parentOf(el) {
        return el.assignedSlot || el.parentElement || el.getRootNode().host || null;
    }
    const media = new Set(['svg', 'img', 'canvas', 'video', 'iframe', 'object', 'embed', 'progress', 'meter']);
    const drawn = new Set(['checkbox', 'radio', 'range', 'color', 'file', 'image']);
    const colors = new Map();
    function plainColors(value) {
        return value.replace(/\b(?:lab|lch|color|hwb)\([^()]*\)/g, color => {
            let plain = colors.get(color);
            if (!plain) {
                pen.canvas.width = 1;
                pen.fillStyle = color;
                pen.fillRect(0, 0, 1, 1);
                const [r, g, b, a = 255] = pen.getImageData(0, 0, 1, 1).data;
                plain = `rgba(${r}, ${g}, ${b}, ${+(a / 255).toFixed(3)})`;
                colors.set(color, plain);
            }
            return plain;
        });
    }
    const clear = (color) => color === 'transparent' || /[,/] ?0(?:\.0+)?%?\)$/.test(color) && /^rgba|\//.test(color);
    const gradients = (image) => !/url\(|image-set|cross-fade|element\(|paint\(|repeating-conic/.test(image) && image.length <= 2048;
    const scaled = (value, scale) => plainColors(scale === 1 ? value
        : value.replace(/(-?[\d.]+(?:e-?\d+)?)px/g, (_, n) => +(n * scale).toFixed(3) + 'px'));
    function add(place, order, rect, name, styles, content) {
        if (layers.length >= 6000)
            throw Error('Over 6,000 layers. Try a smaller viewport.');
        const { x, y, width, height } = rect;
        const raster = content === 'raster';
        placed.push({ order, shown: overlap(rect, place.clip), clippers: place.clippers });
        return layers.push({ parent: place.parent, x, y, width, height, name: label(name, 80), styles, text: raster ? undefined : content?.text, raster }) - 1;
    }
    function addImage(place, order, area, name, styles = {}) {
        const shown = overlap(area, place.clip);
        if (!empty(shown))
            add(place, order, rectOf(shown), name, styles, 'raster');
    }
    function paint(s, scale) {
        const styles = {};
        let complete = true;
        const keep = (key, value = s.getPropertyValue(key)) => { styles[key] = scaled(value, scale); };
        const image = s.backgroundImage;
        const text = s.backgroundClip.includes('text');
        if (!text) {
            if (!clear(s.backgroundColor))
                keep('background-color');
            if (image !== 'none') {
                const edges = px(s.borderTopWidth) + px(s.borderLeftWidth) + px(s.paddingTop) + px(s.paddingLeft);
                if (!gradients(image) || s.backgroundAttachment.includes('fixed') || (edges && /padding|content/.test(s.backgroundClip)))
                    complete = false;
                else {
                    keep('background-image');
                    if (!/^auto(?:, auto)*$/.test(s.backgroundSize)) {
                        for (const key of ['background-size', 'background-position', 'background-repeat'])
                            keep(key);
                    }
                }
            }
        }
        if (s.borderImageSource !== 'none')
            complete = false;
        if (s.opacity !== '1')
            styles.opacity = s.opacity;
        if (s.boxShadow !== 'none')
            keep('box-shadow');
        if (s.outlineStyle !== 'none' && px(s.outlineWidth) && !clear(s.outlineColor)) {
            for (const key of ['outline-width', 'outline-style', 'outline-color', 'outline-offset'])
                keep(key);
        }
        for (const corner of ['top-left', 'top-right', 'bottom-left', 'bottom-right']) {
            const key = `border-${corner}-radius`;
            if (s.getPropertyValue(key) !== '0px')
                keep(key, s.getPropertyValue(key).replace(/[\d.]+e\+\d+px/g, '9999px'));
        }
        for (const side of ['top', 'right', 'bottom', 'left']) {
            const key = 'border-' + side;
            if (s.getPropertyValue(key + '-width') !== '0px') {
                for (const attr of ['width', 'color', 'style'])
                    keep(key + '-' + attr);
            }
        }
        if (s.mixBlendMode !== 'normal')
            keep('mix-blend-mode');
        if (s.backdropFilter !== 'none')
            keep('backdrop-filter');
        if (s.filter !== 'none') {
            if (s.filter.includes('url('))
                complete = false;
            else
                keep('filter');
        }
        if (s.maskImage !== 'none') {
            if (!gradients(s.maskImage) || /exclude|intersect|subtract/.test(s.maskComposite))
                complete = false;
            else
                for (const key of ['mask-image', 'mask-size', 'mask-position', 'mask-repeat'])
                    keep(key);
        }
        if (/^(?:polygon|circle|ellipse|inset)\([^()]*\)$/.test(s.clipPath))
            keep('clip-path');
        else if (s.clipPath !== 'none')
            complete = false;
        return { styles, complete };
    }
    const text = ['font-family', 'font-weight', 'font-style', 'font-size', 'letter-spacing', 'direction'];
    const initial = {
        'text-transform': 'none', 'text-shadow': 'none', 'word-spacing': '0px', 'font-variant-numeric': 'normal',
        'font-feature-settings': 'normal', '-webkit-text-stroke-width': '0px',
    };
    function textStyle(s, scale, decoration = {}) {
        const styles = Object.fromEntries(text.map(key => [key, scaled(s.getPropertyValue(key), scale)]));
        styles.color = plainColors(s.getPropertyValue('-webkit-text-fill-color') || s.color);
        for (const key in initial) {
            const value = s.getPropertyValue(key);
            if (value && value !== initial[key])
                styles[key] = scaled(value, scale);
        }
        if (styles['-webkit-text-stroke-width'])
            styles['-webkit-text-stroke-color'] = plainColors(s.getPropertyValue('-webkit-text-stroke-color'));
        return Object.assign(styles, decoration);
    }
    function scaleOf(el) {
        let x = 1, y = 1;
        for (let up = el; up; up = parentOf(up)) {
            const { transform, scale, rotate } = getComputedStyle(up);
            const m = new DOMMatrix(transform);
            const [sx = 1, sy = sx, sz = 1] = scale === 'none' ? [] : scale.split(' ').map(Number);
            if (!m.is2D || m.b || m.c || rotate !== 'none' || sz !== 1)
                return;
            x *= m.a * sx;
            y *= m.d * sy;
        }
        return x > 0 && y > 0 ? { x, y } : undefined;
    }
    function clippedArea(el, s, r) {
        const nothing = { left: r.left, top: r.top, right: r.left, bottom: r.top };
        if (/^circle\(0(?:px|%)?[ )]/.test(s.clipPath))
            return nothing;
        const inset = /^inset\(([^()]+)\)$/.exec(s.clipPath)?.[1];
        const rect = ['absolute', 'fixed'].includes(s.position) && /^rect\((.+)\)$/.exec(s.clip)?.[1];
        if (!inset && !rect)
            return;
        const scale = scaleOf(el);
        const width = scale ? r.width / scale.x : el instanceof HTMLElement ? el.offsetWidth : r.width;
        const height = scale ? r.height / scale.y : el instanceof HTMLElement ? el.offsetHeight : r.height;
        let left, top, right, bottom;
        if (inset) {
            const sides = inset.split(' round ')[0].trim().split(/\s+/);
            const px = (value, size) => parseFloat(value) * (value.endsWith('%') ? size / 100 : 1);
            const [t = '0', e = t, b = t, l = e] = sides;
            left = px(l, width);
            top = px(t, height);
            right = width - px(e, width);
            bottom = height - px(b, height);
        }
        else {
            const [t, e, b, l] = rect.split(/[,\s]+/).map(parseFloat);
            const or = (value, auto) => value == null || Number.isNaN(value) ? auto : value;
            left = or(l, 0);
            top = or(t, 0);
            right = or(e, width);
            bottom = or(b, height);
        }
        if (left >= right || top >= bottom)
            return nothing;
        return scale && {
            left: r.left + left * scale.x,
            top: r.top + top * scale.y,
            right: r.left + right * scale.x,
            bottom: r.top + bottom * scale.y,
        };
    }
    function turn(s) {
        if (s.transform === 'none' && s.rotate === 'none' && s.scale === 'none')
            return { scale: 1, flat: true };
        let m = new DOMMatrix(s.transform);
        const [sx = 1, sy = sx] = s.scale === 'none' ? [] : s.scale.split(' ').map(Number);
        m = new DOMMatrix().scaleSelf(sx, sy).multiplySelf(m);
        const angle = /^(-?[\d.e-]+)deg$/.exec(s.rotate)?.[1];
        if (angle)
            m = new DOMMatrix().rotateSelf(+angle).multiplySelf(m);
        const near = (value) => Math.abs(value) < 1e-4;
        const flat = [m.m13, m.m14, m.m23, m.m24, m.m31, m.m32, m.m34].every(near) && (s.rotate === 'none' || !!angle);
        if (flat && near(m.b) && near(m.c) && m.a > 0 && m.d > 0)
            return { scale: Math.sqrt(m.a * m.d), flat };
        return { scale: 1, flat, matrix: m };
    }
    function lines(node, style, context) {
        if (!node.data.trim())
            return;
        const outlined = px(style.getPropertyValue('-webkit-text-stroke-width')) && !clear(style.getPropertyValue('-webkit-text-stroke-color'));
        if (clear(style.getPropertyValue('-webkit-text-fill-color')) && !context.ink && !outlined && style.textShadow === 'none')
            return;
        const { flow, scale, ink, cut } = context;
        const { clip } = flow;
        const order = [...context.order, 0, 2, ++sequence];
        const end = node.length;
        range.selectNodeContents(node);
        const bounds = range.getBoundingClientRect();
        if (!intersects(bounds, clip))
            return;
        if (style.writingMode !== 'horizontal-tb')
            return addImage(flow, order, bounds, node.data.trim());
        if (end > 65536)
            throw Error('Text run too long. Try a different page.');
        const preserve = ['pre', 'pre-wrap', 'break-spaces'].includes(style.whiteSpace);
        const value = node.data;
        const rects = range.getClientRects();
        const fits = (limit, from, to) => {
            let lo = from, hi = to;
            while (lo < hi) {
                const mid = Math.ceil((lo + hi) / 2);
                range.setStart(node, from);
                range.setEnd(node, mid);
                if (range.getBoundingClientRect().right > limit)
                    hi = mid - 1;
                else
                    lo = mid;
            }
            return lo;
        };
        for (let start = 0; start < end;) {
            range.setStart(node, start);
            range.setEnd(node, start + 1);
            const first = range.getBoundingClientRect();
            if (first.top >= clip.bottom && style.transform === 'none')
                break;
            let lo = start + 1, hi = end;
            if (rects.length > 1) {
                while (lo < hi) {
                    const mid = Math.ceil((lo + hi) / 2);
                    range.setStart(node, mid - 1);
                    range.setEnd(node, mid);
                    if (range.getBoundingClientRect().top > first.top + first.height / 2)
                        hi = mid - 1;
                    else
                        lo = mid;
                }
            }
            else
                lo = end;
            range.setStart(node, start);
            range.setEnd(node, lo);
            let text = value.slice(start, lo);
            start = lo;
            if (!text.trim())
                continue;
            if (!preserve) {
                text = text.trimStart();
                range.setStart(node, lo - text.length);
                text = text.trimEnd();
                range.setEnd(node, range.startOffset + text.length);
            }
            else
                text = text.replace(/[\r\n]+$/, '');
            let rect = range.getBoundingClientRect();
            if (!rect.width || !rect.height || !intersects(rect, clip))
                continue;
            let source = range.cloneRange();
            if (cut && style.direction === 'ltr') {
                const from = range.startOffset, to = range.endOffset;
                const last = cut.clamp && start < end && value.slice(start).trim() && rect.bottom + rect.height / 2 > cut.bottom;
                if (last || (!cut.clamp && rect.right > cut.right + .5)) {
                    pen.font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
                    const dots = pen.measureText('…').width * scale;
                    if (rect.left + dots > cut.right)
                        continue;
                    const stop = rect.right + dots > cut.right ? fits(cut.right - dots, from, to) : to;
                    range.setStart(node, from);
                    range.setEnd(node, stop);
                    text = value.slice(from, stop).trimEnd() + '…';
                    source = document.createRange();
                    source.setStart(node, from);
                    source.setEnd(node, to);
                    const right = stop > from ? range.getBoundingClientRect().right : rect.left;
                    rect = new DOMRect(rect.left, rect.top, right + dots - rect.left, rect.height);
                }
            }
            if (!preserve)
                text = text.replace(/[ \t\r\n]+/g, ' ');
            const styles = textStyle(style, scale, context.lines);
            styles['line-height'] = rect.height + 'px';
            styles['white-space'] = 'pre';
            if (ink) {
                Object.assign(styles, ink.styles);
                if (styles['background-image']) {
                    styles['background-size'] = `${ink.rect.width}px ${ink.rect.height}px`;
                    styles['background-position'] = `${ink.rect.left - rect.left}px ${ink.rect.top - rect.top}px`;
                }
            }
            pen.font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
            const { fontBoundingBoxAscent: ascent } = pen.measureText('');
            const layer = add(flow, order, rect, label(text.trim(), 60), styles, { text });
            layers[layer].baseline = ascent * scale;
            marks.push({ layer, rect, order, source, kind: 'text', ink: ink?.el, decorated: !!styles['text-shadow'] || !!styles['text-decoration-line'] });
        }
    }
    function generatedRect(s, context, el) {
        const { block, scale } = context;
        if (s.position !== 'absolute' || !block)
            return;
        const own = turn(s);
        if (!own.flat || own.matrix)
            return;
        const [left, top, w, h] = [s.left, s.top, s.width, s.height].map(value => value.endsWith('px') ? parseFloat(value) : NaN);
        if ([left, top, w, h].some(Number.isNaN))
            return;
        const extra = (...keys) => s.boxSizing === 'border-box' ? 0 : keys.reduce((sum, key) => sum + px(s.getPropertyValue(key)), 0);
        const m = new DOMMatrix(s.transform);
        const [tx = 0, ty = 0] = s.translate === 'none' ? [] : s.translate.split(' ').map((value, axis) => value.endsWith('%') ? parseFloat(value) / 100 * (axis ? h : w) : px(value));
        const [ox = 0, oy = 0] = s.transformOrigin.split(' ').map(px);
        const boxWidth = w + extra('padding-left', 'padding-right', 'border-left-width', 'border-right-width');
        const boxHeight = h + extra('padding-top', 'padding-bottom', 'border-top-width', 'border-bottom-width');
        const [ownX = 1, ownY = ownX] = s.scale === 'none' ? [] : s.scale.split(' ').map(Number);
        const sx = ownX * m.a, sy = ownY * m.d;
        const scrolls = block.el === el || block.style.overflow !== 'visible' ? block.el : null;
        const x = px(block.style.borderLeftWidth) - (scrolls?.scrollLeft || 0) + left + px(s.marginLeft) + tx + ownX * m.e + ox * (1 - sx);
        const y = px(block.style.borderTopWidth) - (scrolls?.scrollTop || 0) + top + px(s.marginTop) + ty + ownY * m.f + oy * (1 - sy);
        const corner = block.style.display === 'inline' ? block.el.getClientRects()[0] ?? block.rect : block.rect;
        return new DOMRect(corner.left + x * scale, corner.top + y * scale, boxWidth * sx * scale, boxHeight * sy * scale);
    }
    function addRing(place, order, rect, name, s, scale) {
        if (!s.maskComposite.includes('exclude') || !s.maskClip.includes('content-box'))
            return false;
        const sides = ['Top', 'Right', 'Bottom', 'Left'].map(side => px(s[`padding${side}`]) + px(s[`border${side}Width`]));
        const edge = Math.max(...sides) + Math.min(px(s.borderTopLeftRadius), px(s.width) / 2, px(s.height) / 2) * .3;
        const deep = Math.ceil(edge * scale) + 1;
        if (deep * 2 >= Math.min(rect.width, rect.height))
            return false;
        const { left, top, right, bottom } = rect;
        for (const side of [{ left, top, right, bottom: top + deep }, { left, top: bottom - deep, right, bottom },
            { left, top: top + deep, right: left + deep, bottom: bottom - deep }, { left: right - deep, top: top + deep, right, bottom: bottom - deep }]) {
            addImage(place, order, side, name);
        }
        return true;
    }
    function generated(el, which, context) {
        const s = getComputedStyle(el, '::' + which);
        if (s.content === 'none' || s.content === 'normal' || s.display === 'none' || s.opacity === '0' || s.visibility !== 'visible')
            return true;
        const words = /url\(|counter|attr\(|gradient\(/.test(s.content) || /[^\s\u200b]/.test(s.content.split(' / ')[0].replace(/\\?"/g, ''));
        const edges = ['Top', 'Right', 'Bottom', 'Left'].some(side => px(s[`border${side}Width`]) && !clear(s[`border${side}Color`]));
        if (!words && !edges && clear(s.backgroundColor) && s.backgroundImage === 'none' && s.boxShadow === 'none' && s.backdropFilter === 'none')
            return true;
        const place = s.position === 'absolute' ? context.absolute : context.flow;
        const rect = generatedRect(s, context, el);
        if (!rect)
            return false;
        if (!rect.width || !rect.height || !intersects(rect, place.clip))
            return true;
        const z = +s.zIndex || 0;
        const order = [...context.stack, z, 3, ++sequence];
        const { styles, complete } = paint(s, context.scale * turn(s).scale);
        if (!words && !complete && addRing(place, order, rect, `::${which}`, s, context.scale))
            return true;
        if (words || !complete)
            addImage(place, order, rect, `::${which}`);
        else {
            marks.push({ layer: add(place, order, rect, `::${which}`, styles), rect, order, source: el, kind: which });
        }
        return true;
    }
    function pickedArea(el) {
        const r = el.getBoundingClientRect();
        let { left, top, right, bottom } = r;
        for (let up = parentOf(el); up && up !== document.body && up !== document.documentElement; up = parentOf(up)) {
            const s = getComputedStyle(up), box = up.getBoundingClientRect();
            if (s.overflowX !== 'visible')
                [left, right] = [Math.max(left, box.left), Math.min(right, box.right)];
            if (s.overflowY !== 'visible')
                [top, bottom] = [Math.max(top, box.top), Math.min(bottom, box.bottom)];
        }
        left = Math.floor(Math.max(0, left));
        top = Math.floor(top);
        return new DOMRect(left, top, Math.ceil(Math.min(innerWidth, right)) - left, Math.ceil(bottom) - top);
    }
    function visit(el, context, depth, upright = false) {
        if (el === window.sheetPanel?.host)
            return;
        const s = getComputedStyle(el);
        if (s.display === 'none' || s.opacity === '0' || s.contentVisibility === 'hidden')
            return;
        if (s.display !== 'contents' && !el.checkVisibility())
            return;
        if (depth > 100)
            throw Error('This page is nested too deeply.');
        const tag = el.localName;
        const own = turn(s);
        const boxed = s.display !== 'contents';
        if (boxed && !upright && (own.matrix || !own.flat))
            return turned(el, s, own, context, depth);
        const root = el === document.documentElement;
        const r = el.getBoundingClientRect();
        const scale = context.scale * own.scale;
        const top = boxed && el instanceof HTMLElement && el.matches(':modal, :popover-open');
        const positioned = boxed && s.position !== 'static';
        const outside = s.position === 'absolute' || s.position === 'fixed';
        let place = top || s.position === 'fixed' ? context.fixed : s.position === 'absolute' ? context.absolute : context.flow;
        if (place.clippers === context.flow.clippers)
            place = { ...place, parent: context.flow.parent };
        let { absolute, fixed } = context;
        const holds = boxed && (s.transform !== 'none' || s.rotate !== 'none' || s.scale !== 'none' || s.translate !== 'none' || s.filter !== 'none' ||
            s.backdropFilter !== 'none' || s.perspective !== 'none' || /layout|paint|strict|content/.test(s.contain) || /transform|filter|perspective/.test(s.willChange));
        const indexed = s.zIndex !== 'auto' && (positioned || context.item);
        const stacks = boxed && (root || top || indexed || holds || s.position === 'fixed' || s.position === 'sticky' || s.opacity !== '1' ||
            s.maskImage !== 'none' || s.clipPath !== 'none' || s.mixBlendMode !== 'normal' || s.isolation === 'isolate' || /opacity|z-index/.test(s.willChange));
        const floats = s.float !== 'none' && !outside;
        const whole = context.item || floats || /^inline-/.test(s.display) || s.display === 'table-cell';
        const inline = s.display === 'inline';
        const phase = floats ? 1 : context.item || /^inline/.test(s.display) ? 2 : 0;
        const lifted = positioned || stacks;
        const at = ++sequence;
        const order = root ? [] : top ? [1e9, 3, at] : lifted ? [...context.stack, indexed ? +s.zIndex : 0, 3, at]
            : boxed ? [...context.order, 0, phase, at] : context.order;
        const inner = lifted || whole ? order : context.order;
        const backdrop = lifted || whole ? [...order, -1e9, 0, at] : [...context.order, 0, phase, at + .5];
        const stack = stacks ? order : context.stack;
        const area = boxed && clippedArea(el, s, r);
        if (area) {
            const within = (p) => ({ ...p, clip: overlap(area, p.clip) });
            place = within(place);
            absolute = within(absolute);
            fixed = within(fixed);
            if (empty(place.clip))
                return;
        }
        const visible = boxed && s.visibility === 'visible' && r.width > 0 && r.height > 0 && intersects(r, place.clip);
        const box = !root && el !== document.body && boxed && !inline;
        const clipX = box && s.overflowX !== 'visible';
        const clipY = box && s.overflowY !== 'visible';
        let clip = place.clip;
        if (clipX || clipY) {
            const edge = (side) => px(s[`border${side}Width`]) * scale;
            clip = overlap(clip, {
                left: clipX ? r.left + edge('Left') : -1e6,
                top: clipY ? r.top + edge('Top') : -1e6,
                right: clipX ? r.right - edge('Right') : 1e6,
                bottom: clipY ? r.bottom - edge('Bottom') : 1e6,
            });
        }
        const editable = el instanceof HTMLElement && el.isContentEditable;
        const field = ['input', 'textarea', 'select'].includes(tag) || editable;
        let parent = place.parent;
        let clippers = place.clippers;
        let ink = outside || top ? null : context.ink;
        let photograph = false;
        if (visible) {
            const name = el.getAttribute('aria-label') || el.id || tag;
            const { styles, complete } = paint(s, scale);
            const root = el === painter;
            if (root)
                for (const key of Object.keys(styles))
                    if (key.startsWith('background'))
                        delete styles[key];
            const leaf = !field && !el.shadowRoot && !el.childElementCount &&
                (!el.textContent?.trim() || parseFloat(s.textIndent) <= -r.width);
            const input = el instanceof HTMLInputElement;
            if (s.backgroundClip.includes('text')) {
                if (gradients(s.backgroundImage)) {
                    const fill = { 'background-clip': 'text' };
                    if (s.backgroundImage !== 'none')
                        fill['background-image'] = scaled(s.backgroundImage, scale);
                    if (!clear(s.backgroundColor))
                        fill['background-color'] = plainColors(s.backgroundColor);
                    ink = { rect: r, styles: fill, el };
                }
                else
                    return addImage(place, order, r, (!field && !el.querySelector('[contenteditable]') && el.textContent?.trim()) || name);
            }
            const bitmap = media.has(tag) || (input && drawn.has(el.type)) || (tag === 'textarea' && el.matches(':placeholder-shown')) ||
                (leaf && !root && !complete);
            if (bitmap) {
                if (styles['box-shadow'] && !styles.filter) {
                    const around = Object.fromEntries(Object.entries(styles).filter(([key]) => key === 'box-shadow' || key.endsWith('radius')));
                    parent = add(place, order, r, name, around);
                    return addImage({ ...place, parent }, [...order, 0, 0, 0], r, name);
                }
                if (leaf && addRing(place, order, r, name, s, scale))
                    return;
                return addImage(place, order, r, name);
            }
            if (clipX && clipY)
                styles.overflow = 'hidden';
            else if (clipX)
                styles['overflow-x'] = 'hidden';
            else if (clipY)
                styles['overflow-y'] = 'hidden';
            photograph = !complete && !root;
            let shape = r;
            if (area && styles['clip-path'] && !Object.keys(styles).some(key => /^border|^box-shadow|^background-image|^outline/.test(key))) {
                const [corners] = (s.clipPath.match(/ round ([^/)]+)/)?.[1] ?? '').split('/');
                const [a = '0px', b = a, c = a, d = b] = corners.trim() ? corners.trim().split(/\s+/) : [];
                if (![a, b, c, d].some(corner => corner.endsWith('%'))) {
                    delete styles['clip-path'];
                    Object.entries({ 'top-left': a, 'top-right': b, 'bottom-right': c, 'bottom-left': d }).forEach(([corner, value]) => {
                        if (parseFloat(value))
                            styles[`border-${corner}-radius`] = scaled(value, scale);
                    });
                    styles.overflow = 'hidden';
                    shape = rectOf(area);
                }
            }
            const layer = (styles, content) => {
                const at = add(place, order, shape, content?.text ?? name, styles, content);
                marks.push({ layer: at, rect: r, order, source: el, kind: content ? 'text' : 'box' });
                return at;
            };
            if (input && ['submit', 'button', 'reset'].includes(el.type)) {
                const caption = el.getAttribute('value');
                if (caption) {
                    Object.assign(styles, textStyle(s, scale), { 'text-align': 'center', 'white-space': 'pre',
                        'line-height': Math.max(1, r.height - (px(s.borderTopWidth) + px(s.borderBottomWidth)) * scale) + 'px' });
                    marks.push({ layer: layer(styles, { text: caption }), rect: r, order, source: el, kind: 'box' });
                    return;
                }
            }
            const inset = (px(s.paddingLeft) + px(s.borderLeftWidth)) * scale;
            const inside = new DOMRect(r.left + inset, r.top, Math.max(1, r.width - inset), r.height);
            const caption = (text, name, s) => {
                const layer = add({ ...place, parent }, [...order, 0, 2, at], inside, name, { ...textStyle(s, scale), 'line-height': r.height + 'px', 'white-space': 'pre' }, { text });
                marks.push({ layer, rect: inside, order: [...order, 0, 2, at], source: el, kind: 'text' });
                return layer;
            };
            if (input && el.matches(':placeholder-shown') && el.placeholder.trim()) {
                parent = layer(styles);
                caption(el.placeholder, 'Placeholder', getComputedStyle(el, '::placeholder'));
                return;
            }
            if (el instanceof HTMLSelectElement && el.size < 2 && !el.multiple) {
                const choice = el.selectedOptions[0]?.label.trim();
                parent = layer(styles);
                if (s.appearance !== 'none' || !complete)
                    addImage({ ...place, parent }, backdrop, r, 'Arrow');
                if (choice)
                    caption(choice, choice, s);
                return;
            }
            if (upright || Object.keys(styles).length || el.childElementCount > 1 || s.position === 'fixed' || s.position === 'sticky' || ['header', 'main', 'section', 'article', 'nav', 'footer', 'button'].includes(tag)) {
                parent = layer(styles);
                if (clipX || clipY)
                    clippers = [...clippers, parent];
                if (styles['mask-image'])
                    faded.set(parent, el);
            }
        }
        const block = positioned || holds || root ? { rect: root ? new DOMRect(-scrollX, -scrollY, width, height) : r, style: s, el } : context.block;
        const flow = { parent, clip, clippers };
        const groups = stacks && visible && (s.opacity !== '1' || s.maskImage !== 'none' || s.clipPath !== 'none');
        if (positioned || holds || root)
            absolute = flow;
        else if (groups)
            absolute = { ...absolute, parent };
        if (holds || root)
            fixed = flow;
        else if (groups)
            fixed = { ...fixed, parent };
        const propagates = !(outside || floats || /^inline-/.test(s.display));
        const above = propagates ? context.lines : {};
        const line = s.textDecorationLine;
        const decoration = line === 'none' ? above : {
            'text-decoration-line': line,
            'text-decoration-color': plainColors(s.textDecorationColor),
            'text-decoration-style': s.textDecorationStyle,
            ...(s.textDecorationThickness.endsWith('px') && { 'text-decoration-thickness': scaled(s.textDecorationThickness, scale) }),
            ...(s.textUnderlineOffset.endsWith('px') && { 'text-underline-offset': scaled(s.textUnderlineOffset, scale) }),
        };
        const clamp = s.webkitLineClamp !== 'none' && clipY;
        const cut = inline || !boxed ? context.cut : clamp || (s.textOverflow === 'ellipsis' && clipX)
            ? { right: r.right - (px(s.paddingRight) + px(s.borderRightWidth)) * scale, bottom: r.bottom - (px(s.paddingBottom) + px(s.borderBottomWidth)) * scale, clamp } : null;
        const next = {
            flow, absolute, fixed, block, order: inner, stack, scale, lines: decoration, ink, cut,
            item: boxed ? /flex|grid/.test(s.display) : context.item,
        };
        if (field || el instanceof SVGSVGElement)
            return;
        if (visible && s.display === 'list-item' && (s.listStyleType !== 'none' || s.listStyleImage !== 'none')) {
            if (s.listStylePosition === 'inside')
                photograph = true;
            else {
                const size = px(s.fontSize) * scale;
                const wide = size * (/^(?:disc|circle|square)$/.test(s.listStyleType) ? 1.4 : 2.5);
                const y = r.top + (px(s.paddingTop) + px(s.borderTopWidth)) * scale;
                const x = s.direction === 'rtl' ? r.right : r.left - wide;
                addImage(flow, backdrop, new DOMRect(x, y, wide, Math.min(r.bottom - y, (px(s.lineHeight) || px(s.fontSize) * 1.3) * scale)), 'Marker');
            }
        }
        if (visible && !generated(el, 'before', next))
            photograph = true;
        const children = el instanceof HTMLSlotElement ? el.assignedNodes({ flatten: true }) : (el.shadowRoot || el).childNodes;
        if (!empty(clip) || !positioned) {
            for (const child of children) {
                if (child instanceof Element)
                    visit(child, next, depth + 1);
                else if (child instanceof Text && s.visibility === 'visible')
                    lines(child, s, next);
            }
        }
        if (visible && !generated(el, 'after', next))
            photograph = true;
        if (photograph && !addRing(flow, backdrop, r, name(el), s, scale))
            addImage(flow, backdrop, r, name(el));
    }
    const name = (el) => el.getAttribute('aria-label') || el.id || el.localName;
    function turned(el, s, own, context, depth) {
        const seen = el.getBoundingClientRect();
        const from = layers.length, marked = marks.length;
        const reaches = !!el.querySelector('*') || (seen.width > 0 && seen.height > 0);
        const area = clippedArea(el, s, seen);
        if (!reaches || (area && empty(area)))
            return;
        if (own.flat && own.matrix && el instanceof HTMLElement && !media.has(el.localName)) {
            const before = el.getAttribute('style');
            for (const key of ['rotate', 'scale', 'transition'])
                el.style.setProperty(key, 'none', 'important');
            el.style.setProperty('transform', 'translate(0)', 'important');
            const style = getComputedStyle(el);
            const origin = style.transformOrigin.split(' ').map(px);
            const size = [el.offsetWidth, el.offsetHeight];
            const open = (p) => ({ ...p, clip: everywhere });
            try {
                visit(el, { ...context, flow: open(context.flow), absolute: open(context.absolute), fixed: open(context.fixed) }, depth, true);
            }
            finally {
                el.setAttribute('style', before ?? '');
                if (before === null)
                    el.removeAttribute('style');
            }
            const added = layers.slice(from);
            if (!added.length)
                return;
            if (added.every(l => !l.raster) && added.slice(1).every(l => l.parent !== null && l.parent >= from)) {
                const { a, b, c, d, e, f } = own.matrix;
                const k = context.scale;
                const n = (value) => +value.toFixed(5);
                const part = (axis) => size[axis] ? n(origin[axis] / size[axis] * 100) : 50;
                const layer = layers[from];
                layer.styles.transform = `matrix(${[a, b, c, d, e * k, f * k].map(n).join(', ')})`;
                layer.styles['transform-origin'] = `${part(0)}% ${part(1)}%`;
                for (const p of placed.slice(from))
                    p.shown = overlap(seen, context.flow.clip);
                for (const mark of marks.slice(marked))
                    mark.rect = seen;
                return;
            }
            layers.length = placed.length = from;
            marks.length = marked;
            for (const layer of faded.keys())
                if (layer >= from)
                    faded.delete(layer);
        }
        if (s.visibility !== 'visible')
            return;
        const z = +s.zIndex || 0;
        const place = s.position === 'fixed' ? context.fixed : s.position === 'absolute' ? context.absolute : context.flow;
        addImage(place, [...context.stack, z, 3, ++sequence], seen, name(el));
    }
    function arrange() {
        const compare = (a, b) => {
            for (let i = 0; i < Math.min(a.length, b.length); i++)
                if (a[i] !== b[i])
                    return a[i] - b[i];
            return a.length - b.length;
        };
        const count = layers.length;
        const parents = layers.map(l => l.parent);
        const children = new Map([[null, []]]);
        const reach = [];
        const paints = layers.map(l => l.raster || l.text !== undefined || Object.keys(l.styles).some(key => !/^overflow|radius$|^opacity$/.test(key)));
        const covers = (i, rect) => !!reach[i] && intersects(reach[i], rect) &&
            ((paints[i] && intersects(placed[i].shown, rect)) || children.get(i).some(child => covers(child, rect)));
        const hang = (i, parent, shown) => {
            parents[i] = parent;
            const beside = children.get(parent);
            let at = beside.length;
            while (at && i < count && beside[at - 1] > i && !covers(beside[at - 1], shown))
                at--;
            beside.splice(at, 0, i);
            children.set(i, []);
            reach[i] = shown;
            for (let up = parent; up !== null; up = parents[up]) {
                const r = reach[up];
                reach[up] = { left: Math.min(r.left, shown.left), top: Math.min(r.top, shown.top), right: Math.max(r.right, shown.right), bottom: Math.max(r.bottom, shown.bottom) };
            }
        };
        const sorted = Array.from({ length: count }, (_, i) => i).sort((a, b) => compare(placed[a].order, placed[b].order) || a - b);
        for (const i of sorted) {
            const { shown, clippers } = placed[i];
            let parent = parents[i];
            while (parent !== null && !children.has(parent))
                parent = parents[parent];
            const left = [];
            let passed = [];
            for (let up = parent; up !== null; up = parents[up]) {
                passed.push(up);
                const beside = children.get(parents[up]);
                if (beside.slice(beside.indexOf(up) + 1).some(other => covers(other, shown))) {
                    parent = parents[up];
                    left.push(...passed);
                    passed = [];
                }
            }
            const { x, y, width, height } = layers[i];
            for (const clipper of left.reverse()) {
                const c = layers[clipper];
                const radius = Math.max(0, ...Object.entries(c.styles).filter(([key]) => key.endsWith('radius')).map(([, value]) => value.includes('%') ? Infinity : px(value)));
                const inset = Math.min(radius, c.width / 2, c.height / 2) * .3;
                if (!clippers.includes(clipper) || (x >= c.x + inset && y >= c.y + inset &&
                    x + width <= c.x + c.width - inset && y + height <= c.y + c.height - inset))
                    continue;
                const styles = Object.fromEntries(Object.entries(c.styles).filter(([key]) => /^overflow|radius$/.test(key)));
                const wrapper = layers.push({ ...c, parent, styles, name: c.name }) - 1;
                paints[wrapper] = false;
                placed.push({ order: [], shown, clippers: [] });
                hang(wrapper, parent, shown);
                parent = wrapper;
            }
            hang(i, parent, shown);
        }
        const out = [];
        const write = (i, parent) => {
            const { x, y } = layers[i];
            const at = out.push({ ...layers[i], x: x - frame.x, y: y - frame.y, parent }) - 1;
            for (const child of children.get(i))
                write(child, at);
        };
        for (const i of children.get(null))
            write(i, null);
        return out;
    }
    const rootStyle = getComputedStyle(document.documentElement);
    const plain = (s) => clear(s.backgroundColor) && s.backgroundImage === 'none';
    const painter = !plain(rootStyle) || !document.body ? document.documentElement : document.body;
    try {
        const page = { parent: null, clip: frame, clippers: [] };
        const context = {
            flow: page, absolute: page, fixed: page, block: null, order: [], stack: [], item: false, scale: 1, lines: {}, ink: null, cut: null,
        };
        if (picked) {
            const parent = parentOf(picked);
            let behind = parent;
            while (behind && clear(getComputedStyle(behind).backgroundColor))
                behind = parentOf(behind);
            if (behind)
                add(page, [], frame, 'Background', { 'background-color': plainColors(getComputedStyle(behind).backgroundColor) });
            context.item = !!parent && /flex|grid/.test(getComputedStyle(parent).display);
            context.scale = (parent && scaleOf(parent)?.x) ?? 1;
            visit(picked, context, 0);
            if (layers.length === (behind ? 1 : 0))
                layers.length = placed.length = 0;
        }
        else {
            const painted = getComputedStyle(painter);
            const { styles, complete } = paint(painted, 1);
            const background = Object.fromEntries(Object.entries(styles).filter(([key]) => key.startsWith('background')));
            const dark = /dark/.test(rootStyle.colorScheme) && (!/light/.test(rootStyle.colorScheme) || matchMedia('(prefers-color-scheme: dark)').matches);
            if (dark && !background['background-color'])
                background['background-color'] = 'rgb(18, 18, 18)';
            if (Object.keys(background).length)
                add(page, [], frame, 'Page background', background);
            if (!complete && painted.backgroundImage !== 'none')
                addImage(page, [], frame, 'Page background');
            visit(document.documentElement, context, 0);
        }
        mergeTwins();
        settle();
        if (!layers.length)
            return { error: 'No visible layers found. Let the page load and try again.' };
        if (preparePixels)
            await hideOverImages();
        const title = label(document.title, 120) || location.hostname;
        return { width, height, left: frame.x + scrollX, top: frame.y + scrollY, scrollX, scrollY, name: title, layers: arrange() };
    }
    catch (error) {
        window.restoreSheetText?.();
        return { error: error instanceof Error ? error.message : 'Could not measure the page.' };
    }
    function mergeTwins() {
        const pictures = placed.filter((_, i) => layers[i].raster);
        const seen = new Map();
        layers.forEach((l, i) => {
            if (!l.text)
                return;
            const key = `${l.text}@${Math.round(l.x)},${Math.round(l.y)}`;
            const first = seen.get(key);
            if (first === undefined)
                return seen.set(key, i);
            if (!pictures.some(picture => intersects(picture.shown, placed[i].shown)))
                return;
            for (const twin of [first, i]) {
                const { left, top, right, bottom } = placed[twin].shown;
                Object.assign(layers[twin], { text: undefined, baseline: undefined, raster: true, styles: {}, x: left, y: top, width: right - left, height: bottom - top });
                marks = marks.filter(mark => mark.layer !== twin);
            }
        });
    }
    function settle() {
        const holds = new Set();
        layers.forEach((l, i) => {
            for (let up = l.raster ? i : null; up !== null && !holds.has(up); up = layers[up].parent)
                holds.add(up);
        });
        layers.forEach((l, i) => {
            if (l.raster)
                return;
            const from = l.parent === null ? 1 : inherited.get(l.parent) ?? 1;
            const opacity = from * +(l.styles.opacity ?? 1);
            if (holds.has(i)) {
                delete l.styles.opacity;
                delete l.styles.filter;
                delete l.styles['mix-blend-mode'];
                inherited.set(i, opacity);
                if (opacity < 1)
                    fade(i, opacity);
            }
            else if (opacity < 1)
                l.styles.opacity = String(+opacity.toFixed(4));
        });
    }
    function fade(i, opacity) {
        const l = layers[i];
        const own = Object.entries(l.styles).filter(([key]) => /^(?:background|border|box-shadow|outline|backdrop-filter)/.test(key));
        if (own.every(([key]) => key.endsWith('radius')) || layers.length >= 6000)
            return;
        for (const [key] of own)
            if (!key.endsWith('radius'))
                delete l.styles[key];
        const layer = layers.push({ ...l, parent: i, styles: { ...Object.fromEntries(own), opacity: String(+opacity.toFixed(4)) } }) - 1;
        placed.push({ ...placed[i], order: [...placed[i].order, -1e9, -1] });
        for (const mark of marks)
            if (mark.layer === i)
                mark.layer = layer;
    }
    function typedFields(root = document) {
        const found = [];
        for (const el of root.querySelectorAll('*')) {
            if (el.shadowRoot) {
                roots.push(el.shadowRoot);
                found.push(...typedFields(el.shadowRoot));
            }
            if (el instanceof HTMLInputElement) {
                const typed = drawn.has(el.type) ? el.type === 'file' && !!el.files?.length : !['submit', 'button', 'reset'].includes(el.type) && !el.matches(':placeholder-shown');
                if (typed)
                    found.push(el);
            }
            else if (el instanceof HTMLTextAreaElement ? !el.matches(':placeholder-shown') : el instanceof HTMLSelectElement ? el.multiple || el.size > 1
                : el.hasAttribute('contenteditable') && el.isContentEditable)
                found.push(el);
        }
        return found;
    }
    async function hideOverImages() {
        const images = placed.filter((_, i) => layers[i].raster);
        if (!images.length)
            return;
        const typed = typedFields();
        const above = (a, b) => {
            for (let i = 0; i < Math.min(a.length, b.length); i++)
                if (a[i] !== b[i])
                    return a[i] > b[i];
            return a.length > b.length;
        };
        const under = (order, rect) => images.some(image => intersects(rect, image.shown) && above(image.order, order));
        const solid = /^(?:rgb\([^/]*\)|okl\w+\([^/]*\)|#\w{3}|#\w{6})$/;
        const seeThrough = (styles) => ['background-image', 'box-shadow', 'backdrop-filter', 'mix-blend-mode', 'opacity'].some(key => styles[key]) ||
            Object.entries(styles).some(([key, value]) => key.endsWith('color') && !solid.test(value));
        const faint = (i) => {
            for (let up = i; up !== null; up = layers[up].parent) {
                if (['opacity', 'filter', 'mix-blend-mode', 'mask-image'].some(key => layers[up].styles[key]))
                    return true;
            }
            return false;
        };
        const inside = (a, b) => a.left >= b.left - 1 && a.top >= b.top - 1 && a.right <= b.right + 1 && a.bottom <= b.bottom + 1;
        const opaque = placed.filter((_, i) => !layers[i].raster && solid.test(layers[i].styles['background-color'] ?? '') && !faint(i));
        const hidden = marks.filter(({ layer, rect, order, kind }) => {
            const below = images.filter(image => intersects(rect, image.shown) && above(order, image.order) &&
                !opaque.some(box => inside(rect, box.shown) && above(order, box.order) && above(box.order, image.order)));
            if (!below.length)
                return false;
            if (kind === 'text')
                return !under(order, rect);
            const styles = layers[layer].styles;
            if (!seeThrough(styles) && !faint(layer))
                return false;
            if (!under(order, rect))
                return true;
            if (below.some(image => inside(placed[layer].shown, image.shown))) {
                for (const key of Object.keys(styles))
                    if (/^background|^box-shadow|^backdrop|^mix-blend|^outline|^border-\w+-(?:color|style)/.test(key))
                        delete styles[key];
            }
            return false;
        });
        const veiled = [];
        for (const [layer, el] of faded) {
            if (!layers.some((l, i) => l.raster && within(i, layer)))
                continue;
            if (images.some(image => above(placed[layer].order, image.order) && intersects(placed[layer].shown, image.shown))) {
                for (const key of Object.keys(layers[layer].styles))
                    if (key.startsWith('mask'))
                        delete layers[layer].styles[key];
            }
            else
                veiled.push(el);
        }
        if (!hidden.length && !veiled.length && !typed.length)
            return;
        const id = `sheet-capture-${crypto.getRandomValues(new Uint32Array(2)).join('-')}`;
        const marker = `data-${id}`;
        const ranges = new Highlight();
        const marked = new Map();
        const mark = (el, kind) => marked.set(el, (marked.get(el) ?? new Set()).add(kind));
        for (const { source, kind, ink, decorated } of hidden) {
            if (source instanceof Range) {
                ranges.add(source);
                if (ink)
                    mark(ink, 'box');
                for (let owner = decorated ? source.startContainer.parentElement : null; owner; owner = owner.parentElement) {
                    mark(owner, 'lines');
                    if (getComputedStyle(owner).display !== 'inline')
                        break;
                }
            }
            else
                mark(source, kind);
        }
        for (const el of typed) {
            mark(el, 'text');
            const around = [];
            for (let up = parentOf(el); up; up = parentOf(up))
                around.push(up);
            for (const part of [el, ...el.querySelectorAll('*'), ...around]) {
                if (getComputedStyle(part).backgroundClip.includes('text'))
                    mark(part, 'cutout');
            }
        }
        for (const el of veiled)
            mark(el, 'fade');
        const mask = new CSSStyleSheet();
        const on = (kind) => `[${marker}~=${kind}]`;
        mask.replaceSync(`
      ::highlight(${id}) { color: transparent !important }
      ::highlight(${id}), ${on('text')}, ${on('text')}::placeholder {
        -webkit-text-fill-color: transparent !important; -webkit-text-stroke-color: transparent !important;
      }
      ${on('text')}, ${on('text')}::placeholder, ${on('lines')} {
        text-shadow: none !important; text-decoration-color: transparent !important;
      }
      ${on('text')} * {
        -webkit-text-fill-color: transparent !important; -webkit-text-stroke-color: transparent !important;
        text-shadow: none !important; text-decoration-color: transparent !important;
      }
      ${on('text')}::file-selector-button { -webkit-text-fill-color: currentcolor !important }
      ${on('box')} {
        background-color: transparent !important; background-image: none !important; border-color: transparent !important;
        box-shadow: none !important; outline-color: transparent !important; backdrop-filter: none !important;
      }
      ${on('cutout')} { background-color: transparent !important; background-image: none !important }
      ${on('before')}::before, ${on('after')}::after { opacity: 0 !important; transition: none !important }
      ${on('fade')} { mask-image: none !important }
      [${marker}] { transition: none !important }`);
        const restore = () => {
            clearTimeout(timer);
            CSS.highlights.delete(id);
            for (const el of marked.keys())
                el.removeAttribute(marker);
            for (const root of roots) {
                const at = root.adoptedStyleSheets.indexOf(mask);
                if (at >= 0)
                    root.adoptedStyleSheets.splice(at, 1);
            }
            delete window.restoreSheetText;
        };
        const timer = window.restoreSheetPage ? undefined : setTimeout(restore, 8000);
        window.restoreSheetText = restore;
        CSS.highlights.set(id, ranges);
        for (const [el, kinds] of marked)
            el.setAttribute(marker, [...kinds].join(' '));
        for (const root of roots)
            root.adoptedStyleSheets.push(mask);
        await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(resolve, 80))));
    }
}
