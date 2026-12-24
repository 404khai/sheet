import { attachNativeView, claimPickedFile, claimWebFile, focusA11y, focusNativeView, mount, navigatorPlatformHint, openFilePicker, pastedImage, pickedFile, readPickedFileRange, readPickedFile, readWebFile, releasePickedFile, releaseWebFile, scheduleA11yIdle, scheduleA11y, scheduleTouchHoldConfirm, setFullScreen, showMenu, syncA11y, syncAutoscroll, syncClickThrough, syncCopy, syncDropClaimed, syncDrop, syncFamilies, syncFieldCopy, syncGesture, syncInhibitShortcuts, syncKeepAwake, syncKey, syncMediaKeys, syncNativeViews, syncPage, syncRuneFocus, syncScrollX, syncSecondary, syncTouchHandles, syncVisualViewport, syncWebImages, syncWheel, sync, takePointerTelemetry, takeTouchTelemetry, takeWebGesture, takeWheelMeta, webFile, writePickedFile } from './snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js';
import { putRgbaStrip } from './snippets/rune-bcdf3621eaa7cec8/src/platform/web/cpu_canvas.js';
import { createGlUploader, uploadGlRects } from './snippets/rune-bcdf3621eaa7cec8/src/platform/web/cpu_canvas_gl.js';
import { dispatchGpuFallback, dispatchPanic, gpuSummary, probeWebGpuCanvas, watchGpu, watchWebglContext } from './snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js';
import { createOwnedCanvas } from './snippets/rune-bcdf3621eaa7cec8/src/platform/web/islands/js_bridge.js';
import { beginPartialReplay, beginRangeReplay, popGroupScope, rangeReady, settleRange } from './snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js';
import { addFontFace, assignLink, currentUrl, fetchBytes, nextIdle, objectUrl, openLink, printHtml, printPdf, printRgbaPages, pushUrl, readClipboard, replaceUrl, resolveLink, resolveUrl, revokeUrl, scheduleIdleTask, setConfirmLeave, setCursor, styleInlineCanvas, syncLocation, systemHourCycle, viewport, writeClipboardImage, writeClipboard } from './snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js';
import { beginRenderPass1, bindEntryBuffer, bindEntryResource, copyBufferToTexture, copyTextureToBuffer, copyTextureToTexture, queueWriteTexture } from './snippets/rune-gpu-4303e599f0048915/src/webgpu/hot.js';
import { acquireBitmapGpuSource, cancelFetch, closeBitmap, readBitmapRgba } from './snippets/rune-image-290a1f3643548f35/src/from_url.js';
import { wordBounds } from './snippets/rune-text-3b942e9dab7e9790/src/segmenter/web.js';
import { measureRun, rasterizeBatch, rasterize } from './snippets/rune-text-fonts-c55f22749241df22/src/fonts/platform_text.js';
import { browserPlatform } from './snippets/rune-text-raster-d0ea3afe13fe1fbc/src/raster/browser_platform.js';
import { add_passive_listener } from './snippets/rune-window-24441365a5c360a3/inline0.js';
import * as import1 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js"
import * as import2 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js"
import * as import3 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js"
import * as import4 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js"
import * as import5 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js"
import * as import6 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js"
import * as import7 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js"
import * as import8 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js"
import * as import9 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js"
import * as import10 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js"
import * as import11 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js"
import * as import12 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js"
import * as import13 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js"
import * as import14 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js"
import * as import15 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import16 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js"
import * as import17 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import18 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js"
import * as import19 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js"
import * as import20 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/service_worker.js"
import * as import21 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js"
import * as import22 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js"
import * as import23 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js"
import * as import24 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js"
import * as import25 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js"
import * as import26 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/cpu_canvas_gl.js"
import * as import27 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/cpu_canvas_gl.js"
import * as import28 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import29 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import30 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import31 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import32 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import33 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js"
import * as import34 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import35 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import36 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import37 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import38 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js"
import * as import39 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import40 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import41 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import42 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import43 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/cpu_canvas_gl.js"
import * as import44 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js"
import * as import45 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/cpu_canvas.js"
import * as import46 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js"
import * as import47 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js"
import * as import48 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js"
import * as import49 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js"
import * as import50 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js"
import * as import51 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import52 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js"
import * as import53 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import54 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js"
import * as import55 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import56 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/islands/js_bridge.js"
import * as import57 from "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js"
import * as import58 from "./snippets/rune-text-3b942e9dab7e9790/src/segmenter/web.js"
import * as import59 from "./snippets/rune-text-raster-d0ea3afe13fe1fbc/src/raster/browser_platform.js"
import * as import60 from "./snippets/rune-gpu-4303e599f0048915/src/webgpu/hot.js"
import * as import61 from "./snippets/rune-gpu-4303e599f0048915/src/webgpu/hot.js"
import * as import62 from "./snippets/rune-gpu-4303e599f0048915/src/webgpu/hot.js"
import * as import63 from "./snippets/rune-image-290a1f3643548f35/src/from_url.js"


/**
 * JavaScript-facing handle returned by [`mount_rune_island`].
 *
 * Supports multiple independent islands on one page and idempotent [`Self::unmount`] (safe under
 * React `<StrictMode>` mount → unmount → remount cycles). Dropping the handle also unmounts the
 * island and removes any Rune-owned child `<canvas>`.
 */
export class JsIslandHandle {
    static __wrap(ptr) {
        const obj = Object.create(JsIslandHandle.prototype);
        obj.__wbg_ptr = ptr;
        JsIslandHandleFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        JsIslandHandleFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_jsislandhandle_free(ptr, 0);
    }
    /**
     * Whether the underlying island is currently mounted and has not been unmounted.
     * @returns {boolean}
     */
    is_mounted() {
        const ret = wasm.jsislandhandle_is_mounted(this.__wbg_ptr);
        return ret !== 0;
    }
    /**
     * Registered name of this island.
     * @returns {string}
     */
    name() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.jsislandhandle_name(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * Unmounts the island, detaching its observers, listeners, and runtime, and removing any
     * `<canvas>` Rune created inside a container host element. Safe to call more than once.
     */
    unmount() {
        wasm.jsislandhandle_unmount(this.__wbg_ptr);
    }
    /**
     * Delivers a JSON-encoded props update to the island.
     *
     * Returns an error if the handle has already been unmounted or if parsing `props_json` fails.
     * @param {string} props_json
     */
    update(props_json) {
        const ptr0 = passStringToWasm0(props_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.jsislandhandle_update(this.__wbg_ptr, ptr0, len0);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
}
if (Symbol.dispose) JsIslandHandle.prototype[Symbol.dispose] = JsIslandHandle.prototype.free;

/**
 * Mounts the registered Rune island `name` into `element`.
 *
 * `element` may be either an `HTMLCanvasElement` (mounted directly and preserved on unmount) or a
 * container `HTMLElement` (Rune creates a `100% × 100%` child `<canvas>` and removes it on
 * unmount). Passing a container element is recommended for React `<StrictMode>` so each remount
 * receives a fresh `<canvas>`. When `props_json` is omitted (`null`/`undefined`) or blank, `"{}"`
 * is passed to the island factory.
 * @param {Element} element
 * @param {string} name
 * @param {string | null} [props_json]
 * @returns {JsIslandHandle}
 */
export function mount_rune_island(element, name, props_json) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(name, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = isLikeNone(props_json) ? 0 : passStringToWasm0(props_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.mount_rune_island(element, ptr0, len0, ptr1, len1);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return JsIslandHandle.__wrap(ret[0]);
}

export function start() {
    wasm.start();
}
function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbg___wbindgen_boolean_get_4f1baf9a00be3c74: function(arg0) {
            const v = arg0;
            const ret = typeof(v) === 'boolean' ? v : undefined;
            return isLikeNone(ret) ? 0xFFFFFF : ret ? 1 : 0;
        },
        __wbg___wbindgen_debug_string_f249a2a76caa9a55: function(arg0, arg1) {
            const ret = debugString(arg1);
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg___wbindgen_is_falsy_d864b623500ae65d: function(arg0) {
            const ret = !arg0;
            return ret;
        },
        __wbg___wbindgen_is_function_741ff2bb612836f5: function(arg0) {
            const ret = typeof(arg0) === 'function';
            return ret;
        },
        __wbg___wbindgen_is_null_c22311b1cc228e3a: function(arg0) {
            const ret = arg0 === null;
            return ret;
        },
        __wbg___wbindgen_is_object_8b968c3ab8e96595: function(arg0) {
            const val = arg0;
            const ret = typeof(val) === 'object' && val !== null;
            return ret;
        },
        __wbg___wbindgen_is_undefined_be5b34249ff1fc15: function(arg0) {
            const ret = arg0 === undefined;
            return ret;
        },
        __wbg___wbindgen_jsval_eq_38d7bfbe4cc84039: function(arg0, arg1) {
            const ret = arg0 === arg1;
            return ret;
        },
        __wbg___wbindgen_memory_17a1178bc3328ea3: function() {
            const ret = wasm.memory;
            return ret;
        },
        __wbg___wbindgen_number_get_934b640d0889af78: function(arg0, arg1) {
            const obj = arg1;
            const ret = typeof(obj) === 'number' ? obj : undefined;
            getDataViewMemory0().setFloat64((arg0 >>> 0) + 8 * 1, isLikeNone(ret) ? 0 : ret, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, !isLikeNone(ret), true);
        },
        __wbg___wbindgen_string_get_7ce8eee7fd327545: function(arg0, arg1) {
            const obj = arg1;
            const ret = typeof(obj) === 'string' ? obj : undefined;
            var ptr1 = isLikeNone(ret) ? 0 : passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            var len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg___wbindgen_throw_4c88d8bf264fd984: function(arg0, arg1) {
            throw new Error(getStringFromWasm0(arg0, arg1));
        },
        __wbg__wbg_cb_unref_09736879a3f67559: function(arg0) {
            arg0._wbg_cb_unref();
        },
        __wbg_abort_f8d1589eb0c65ee2: function(arg0) {
            arg0.abort();
        },
        __wbg_acquireBitmapGpuSource_38e496aaa280dac4: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = acquireBitmapGpuSource(arg0 >>> 0, arg1 >>> 0, arg2 >>> 0);
            return ret;
        }, arguments); },
        __wbg_activeElement_6c30fe7fda33ef51: function(arg0) {
            const ret = arg0.activeElement;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_addEventListener_847fd86b8c33ec43: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            arg0.addEventListener(getStringFromWasm0(arg1, arg2), arg3);
        }, arguments); },
        __wbg_addFontFace_b4ab9fcb75bcb637: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7) {
            addFontFace(getStringFromWasm0(arg0, arg1), getArrayU8FromWasm0(arg2, arg3), getStringFromWasm0(arg4, arg5), getStringFromWasm0(arg6, arg7));
        }, arguments); },
        __wbg_addListener_2b9e33a7d961fe62: function() { return handleError(function (arg0, arg1) {
            arg0.addListener(arg1);
        }, arguments); },
        __wbg_add_passive_listener_5fbaa10e00404c17: function(arg0, arg1, arg2, arg3) {
            add_passive_listener(arg0, getStringFromWasm0(arg1, arg2), arg3);
        },
        __wbg_alert_97bd30812974a43e: function() { return handleError(function (arg0, arg1, arg2) {
            arg0.alert(getStringFromWasm0(arg1, arg2));
        }, arguments); },
        __wbg_altKey_423da1d67b588078: function(arg0) {
            const ret = arg0.altKey;
            return ret;
        },
        __wbg_altKey_f158b37d4bccf5ff: function(arg0) {
            const ret = arg0.altKey;
            return ret;
        },
        __wbg_appendChild_dbf7ad2f48413560: function() { return handleError(function (arg0, arg1) {
            const ret = arg0.appendChild(arg1);
            return ret;
        }, arguments); },
        __wbg_architecture_7393fb53872a779a: function(arg0, arg1) {
            const ret = arg1.architecture;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_assignLink_fb8848b5f42b233c: function() { return handleError(function (arg0, arg1) {
            assignLink(getStringFromWasm0(arg0, arg1));
        }, arguments); },
        __wbg_attachNativeView_310a4c8340f8e649: function(arg0, arg1, arg2, arg3, arg4, arg5) {
            attachNativeView(arg0, getStringFromWasm0(arg1, arg2), arg3, arg4, arg5 !== 0);
        },
        __wbg_beginPartialReplay_fe9f10b86882982d: function(arg0, arg1, arg2) {
            const ret = beginPartialReplay(arg0, arg1, arg2 >>> 0);
            return ret;
        },
        __wbg_beginRangeReplay_50ded815df654443: function(arg0, arg1, arg2, arg3) {
            const ret = beginRangeReplay(arg0, arg1, arg2 >>> 0, arg3 >>> 0);
            return ret;
        },
        __wbg_beginRenderPass1_875f1e5c951e1d40: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9, arg10, arg11) {
            const ret = beginRenderPass1(arg0, arg1, arg2, arg3 !== 0, arg4 >>> 0, arg5, arg6 !== 0, arg7, arg8, arg9, arg10, arg11 !== 0);
            return ret;
        },
        __wbg_beginRenderPass_6a1817ad09ea19de: function(arg0, arg1) {
            const ret = arg0.beginRenderPass(arg1);
            return ret;
        },
        __wbg_bindEntryBuffer_3fa2f971347a8923: function(arg0, arg1, arg2, arg3, arg4) {
            const ret = bindEntryBuffer(arg0 >>> 0, arg1, arg2, arg3 !== 0, arg4);
            return ret;
        },
        __wbg_bindEntryResource_1ba372a453017757: function(arg0, arg1) {
            const ret = bindEntryResource(arg0 >>> 0, arg1);
            return ret;
        },
        __wbg_blob_00496e3276756b57: function() { return handleError(function (arg0) {
            const ret = arg0.blob();
            return ret;
        }, arguments); },
        __wbg_blockSize_4a396ef99671a8a3: function(arg0) {
            const ret = arg0.blockSize;
            return ret;
        },
        __wbg_body_0da01a9a056907d8: function(arg0) {
            const ret = arg0.body;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_body_5f971cbc6950ca4f: function(arg0) {
            const ret = arg0.body;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_brand_dc89bd647451dc62: function(arg0, arg1) {
            const ret = arg1.brand;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_brands_3534500e22b116c4: function(arg0) {
            const ret = arg0.brands;
            return ret;
        },
        __wbg_browserPlatform_cc324f18506c17bb: function(arg0) {
            const ret = browserPlatform();
            var ptr1 = isLikeNone(ret) ? 0 : passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            var len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_buffer_0eaa216bac6b8749: function(arg0) {
            const ret = arg0.buffer;
            return ret;
        },
        __wbg_button_653210370515dd71: function(arg0) {
            const ret = arg0.button;
            return ret;
        },
        __wbg_buttons_6c3569a451cd3176: function(arg0) {
            const ret = arg0.buttons;
            return ret;
        },
        __wbg_byteLength_c5f3c188d5252e5b: function(arg0) {
            const ret = arg0.byteLength;
            return ret;
        },
        __wbg_call_40b008ba32f73991: function() { return handleError(function (arg0, arg1) {
            const ret = arg0.call(arg1);
            return ret;
        }, arguments); },
        __wbg_call_a410eb4b59ed5965: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.call(arg1, arg2);
            return ret;
        }, arguments); },
        __wbg_call_fc92fee6137d452d: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            const ret = arg0.call(arg1, arg2, arg3);
            return ret;
        }, arguments); },
        __wbg_cancelFetch_74ca4047070639d7: function(arg0) {
            cancelFetch(arg0 >>> 0);
        },
        __wbg_claimPickedFile_c11a1631c09d195d: function(arg0) {
            const ret = claimPickedFile(arg0 >>> 0);
            return ret;
        },
        __wbg_claimWebFile_756916297507a47d: function(arg0) {
            const ret = claimWebFile(arg0 >>> 0);
            return ret;
        },
        __wbg_clearTimeout_fd2c5dfcf4c67f84: function(arg0, arg1) {
            arg0.clearTimeout(arg1);
        },
        __wbg_clientHeight_b40e8971aed9fa2b: function(arg0) {
            const ret = arg0.clientHeight;
            return ret;
        },
        __wbg_clientLeft_c7af5013c687b778: function(arg0) {
            const ret = arg0.clientLeft;
            return ret;
        },
        __wbg_clientTop_e30b3713fd182206: function(arg0) {
            const ret = arg0.clientTop;
            return ret;
        },
        __wbg_clientWidth_269ea87f17b863bf: function(arg0) {
            const ret = arg0.clientWidth;
            return ret;
        },
        __wbg_clientX_9c6da6b8254d7b6b: function(arg0) {
            const ret = arg0.clientX;
            return ret;
        },
        __wbg_clientY_afa13f912372ee70: function(arg0) {
            const ret = arg0.clientY;
            return ret;
        },
        __wbg_closeBitmap_b5d67a1ff3808f67: function(arg0) {
            closeBitmap(arg0 >>> 0);
        },
        __wbg_code_f0359f3273037430: function(arg0, arg1) {
            const ret = arg1.code;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_configure_391e4d281bfe54f6: function() { return handleError(function (arg0, arg1) {
            arg0.configure(arg1);
        }, arguments); },
        __wbg_contentRect_efd2ab04babd2afb: function(arg0) {
            const ret = arg0.contentRect;
            return ret;
        },
        __wbg_copyBufferToBuffer_dc45f240d38b6a45: function(arg0, arg1, arg2, arg3, arg4, arg5) {
            arg0.copyBufferToBuffer(arg1, arg2, arg3, arg4, arg5);
        },
        __wbg_copyBufferToTexture_5e09095e3ad8fc63: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9, arg10, arg11, arg12, arg13, arg14, arg15) {
            copyBufferToTexture(arg0, arg1, arg2, arg3 !== 0, arg4 >>> 0, arg5 !== 0, arg6 >>> 0, arg7, arg8 >>> 0, arg9 >>> 0, arg10 >>> 0, arg11 >>> 0, arg12, arg13 >>> 0, arg14 >>> 0, arg15 >>> 0);
        },
        __wbg_copyExternalImageToTexture_339b0f5724e0a2cb: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            arg0.copyExternalImageToTexture(arg1, arg2, arg3);
        }, arguments); },
        __wbg_copyTextureToBuffer_7aee2438a49ab0ef: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9, arg10, arg11, arg12, arg13, arg14, arg15) {
            copyTextureToBuffer(arg0, arg1, arg2 >>> 0, arg3 >>> 0, arg4 >>> 0, arg5 >>> 0, arg6, arg7, arg8, arg9 !== 0, arg10 >>> 0, arg11 !== 0, arg12 >>> 0, arg13 >>> 0, arg14 >>> 0, arg15 >>> 0);
        },
        __wbg_copyTextureToTexture_077bf7e5a5539462: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9, arg10, arg11, arg12, arg13, arg14, arg15) {
            copyTextureToTexture(arg0, arg1, arg2 >>> 0, arg3 >>> 0, arg4 >>> 0, arg5 >>> 0, arg6, arg7, arg8 >>> 0, arg9 >>> 0, arg10 >>> 0, arg11 >>> 0, arg12, arg13 >>> 0, arg14 >>> 0, arg15 >>> 0);
        },
        __wbg_createBindGroupLayout_08cf97bfef96ba21: function(arg0, arg1) {
            const ret = arg0.createBindGroupLayout(arg1);
            return ret;
        },
        __wbg_createBuffer_b7b66aae6bfb27a4: function(arg0, arg1) {
            const ret = arg0.createBuffer(arg1);
            return ret;
        },
        __wbg_createCommandEncoder_df8bd1d056095e37: function(arg0) {
            const ret = arg0.createCommandEncoder();
            return ret;
        },
        __wbg_createElement_de4a31ed2fb252be: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.createElement(getStringFromWasm0(arg1, arg2));
            return ret;
        }, arguments); },
        __wbg_createGlUploader_c26574cab1c78ed2: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = createGlUploader(arg0, arg1 !== 0, arg2);
            return ret;
        }, arguments); },
        __wbg_createImageData_228bc3f609f748a8: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.createImageData(arg1, arg2);
            return ret;
        }, arguments); },
        __wbg_createObjectURL_45693a1454d24dac: function() { return handleError(function (arg0, arg1) {
            const ret = URL.createObjectURL(arg1);
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        }, arguments); },
        __wbg_createOwnedCanvas_31442c729cc4178f: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = createOwnedCanvas(arg0, getStringFromWasm0(arg1, arg2));
            return ret;
        }, arguments); },
        __wbg_createPipelineLayout_a2a09b8653f826c6: function(arg0, arg1) {
            const ret = arg0.createPipelineLayout(arg1);
            return ret;
        },
        __wbg_createRenderPipeline_d329433ce7e53ca8: function(arg0, arg1) {
            const ret = arg0.createRenderPipeline(arg1);
            return ret;
        },
        __wbg_createSampler_967d8d8aaf55d9ce: function(arg0, arg1) {
            const ret = arg0.createSampler(arg1);
            return ret;
        },
        __wbg_createShaderModule_8f86f912757ce72a: function(arg0, arg1) {
            const ret = arg0.createShaderModule(arg1);
            return ret;
        },
        __wbg_createTexture_6d7fee16f7faec0d: function(arg0, arg1) {
            const ret = arg0.createTexture(arg1);
            return ret;
        },
        __wbg_createView_06251a79bf3485f2: function(arg0) {
            const ret = arg0.createView();
            return ret;
        },
        __wbg_createView_4a4b151b0ffb9c56: function(arg0, arg1) {
            const ret = arg0.createView(arg1);
            return ret;
        },
        __wbg_crypto_56d59c4d711676e1: function() { return handleError(function (arg0) {
            const ret = arg0.crypto;
            return ret;
        }, arguments); },
        __wbg_cssText_8983fdb651839fa6: function(arg0, arg1) {
            const ret = arg1.cssText;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_ctrlKey_97b77227d0599549: function(arg0) {
            const ret = arg0.ctrlKey;
            return ret;
        },
        __wbg_ctrlKey_b7978e4cf78dc62b: function(arg0) {
            const ret = arg0.ctrlKey;
            return ret;
        },
        __wbg_currentUrl_97ed954526ad38e6: function(arg0) {
            const ret = currentUrl();
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_data_bf4b5c8a5fc46441: function(arg0, arg1) {
            const ret = arg1.data;
            const ptr1 = passArray8ToWasm0(ret, wasm.__wbindgen_malloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_decode_7bb84b72e1772cfe: function(arg0) {
            const ret = arg0.decode();
            return ret;
        },
        __wbg_deltaMode_d2ba7673c0228446: function(arg0) {
            const ret = arg0.deltaMode;
            return ret;
        },
        __wbg_deltaX_6ad2483f3f4c0349: function(arg0) {
            const ret = arg0.deltaX;
            return ret;
        },
        __wbg_deltaY_37dc0a54748a91f4: function(arg0) {
            const ret = arg0.deltaY;
            return ret;
        },
        __wbg_description_c1c517b40946a1f1: function(arg0, arg1) {
            const ret = arg1.description;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_destroy_3fcb19f93a29f990: function(arg0) {
            arg0.destroy();
        },
        __wbg_destroy_a558650dcf77c0a7: function(arg0) {
            arg0.destroy();
        },
        __wbg_destroy_dbfcc54c55415ddc: function(arg0) {
            arg0.destroy();
        },
        __wbg_devicePixelContentBoxSize_762c920a20c8b97f: function(arg0) {
            const ret = arg0.devicePixelContentBoxSize;
            return ret;
        },
        __wbg_devicePixelRatio_90ee4024cee5d5f4: function(arg0) {
            const ret = arg0.devicePixelRatio;
            return ret;
        },
        __wbg_device_c05de17959152379: function(arg0, arg1) {
            const ret = arg1.device;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_disconnect_098ee921e4c012a2: function(arg0) {
            arg0.disconnect();
        },
        __wbg_disconnect_cfb0d06aca1c1b50: function(arg0) {
            arg0.disconnect();
        },
        __wbg_dispatchGpuFallback_45f55d415de12fcb: function(arg0, arg1, arg2, arg3, arg4) {
            const ret = dispatchGpuFallback(arg0, getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4));
            return ret;
        },
        __wbg_dispatchPanic_e52ceb0ff0d7dfda: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7) {
            const ret = dispatchPanic(arg0, getStringFromWasm0(arg1, arg2), arg3, getStringFromWasm0(arg4, arg5), arg6, arg7 !== 0);
            return ret;
        },
        __wbg_documentElement_5e44e37dd0181a81: function(arg0) {
            const ret = arg0.documentElement;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_document_3b5c3071b43e97ee: function(arg0) {
            const ret = arg0.document;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_done_57e08d0be6e30c02: function(arg0) {
            const ret = arg0.done;
            return ret;
        },
        __wbg_drawImage_fc34cd2a3f0d40d7: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4, arg5) {
            arg0.drawImage(arg1, arg2, arg3, arg4, arg5);
        }, arguments); },
        __wbg_draw_e6a9004d04e9ca5d: function(arg0, arg1, arg2, arg3, arg4) {
            arg0.draw(arg1 >>> 0, arg2 >>> 0, arg3 >>> 0, arg4 >>> 0);
        },
        __wbg_encodeURIComponent_e0d7769acee2dcb5: function(arg0, arg1) {
            const ret = encodeURIComponent(getStringFromWasm0(arg0, arg1));
            return ret;
        },
        __wbg_end_3154fd962ec5b4e9: function(arg0) {
            arg0.end();
        },
        __wbg_error_7cb34189c1c1acbb: function(arg0) {
            const ret = arg0.error;
            return ret;
        },
        __wbg_error_d1fc0193610e0e39: function(arg0) {
            console.error(arg0);
        },
        __wbg_features_77fdf075dea6808e: function(arg0) {
            const ret = arg0.features;
            return ret;
        },
        __wbg_features_e51e63d697869bd3: function(arg0) {
            const ret = arg0.features;
            return ret;
        },
        __wbg_fetchBytes_8f721edf4fb25d47: function(arg0, arg1) {
            const ret = fetchBytes(getStringFromWasm0(arg0, arg1));
            return ret;
        },
        __wbg_fetch_21015a0a4570ab44: function(arg0, arg1, arg2, arg3) {
            const ret = arg0.fetch(getStringFromWasm0(arg1, arg2), arg3);
            return ret;
        },
        __wbg_finish_9e2f1aca80f3d022: function(arg0) {
            const ret = arg0.finish();
            return ret;
        },
        __wbg_firstElementChild_a60f6eaf7d453487: function(arg0) {
            const ret = arg0.firstElementChild;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_firstElementChild_bf27efeffbf39060: function(arg0) {
            const ret = arg0.firstElementChild;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_focusA11y_b8fbaf260a5db6d5: function(arg0, arg1, arg2) {
            focusA11y(arg0, getStringFromWasm0(arg1, arg2));
        },
        __wbg_focusNativeView_c6c939b96b15957b: function(arg0, arg1, arg2) {
            focusNativeView(arg0, getStringFromWasm0(arg1, arg2));
        },
        __wbg_focus_d5e2fdbdb56416f0: function() { return handleError(function (arg0) {
            arg0.focus();
        }, arguments); },
        __wbg_getAttribute_c7b80d4010284561: function(arg0, arg1, arg2, arg3) {
            const ret = arg1.getAttribute(getStringFromWasm0(arg2, arg3));
            var ptr1 = isLikeNone(ret) ? 0 : passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            var len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_getBoundingClientRect_329ca748ec918b0c: function(arg0) {
            const ret = arg0.getBoundingClientRect();
            return ret;
        },
        __wbg_getCoalescedEvents_1a5b79e404343ee4: function(arg0) {
            const ret = arg0.getCoalescedEvents();
            return ret;
        },
        __wbg_getCoalescedEvents_2501c2ee3e873323: function(arg0) {
            const ret = arg0.getCoalescedEvents;
            return ret;
        },
        __wbg_getComputedStyle_3be93eadae0000a9: function() { return handleError(function (arg0, arg1) {
            const ret = arg0.getComputedStyle(arg1);
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        }, arguments); },
        __wbg_getContext_1938edb9a972f63d: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.getContext(getStringFromWasm0(arg1, arg2));
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        }, arguments); },
        __wbg_getContext_9d32151c28a36ed6: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            const ret = arg0.getContext(getStringFromWasm0(arg1, arg2), arg3);
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        }, arguments); },
        __wbg_getContext_d93f904b714852ae: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.getContext(getStringFromWasm0(arg1, arg2));
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        }, arguments); },
        __wbg_getCurrentTexture_01ef2aa6829d5818: function() { return handleError(function (arg0) {
            const ret = arg0.getCurrentTexture();
            return ret;
        }, arguments); },
        __wbg_getElementById_6ac0eb206d631a1a: function(arg0, arg1, arg2) {
            const ret = arg0.getElementById(getStringFromWasm0(arg1, arg2));
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_getElementById_7ee213db584f37b0: function(arg0, arg1, arg2) {
            const ret = arg0.getElementById(getStringFromWasm0(arg1, arg2));
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_getImageData_45c2151e5321bb89: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4) {
            const ret = arg0.getImageData(arg1, arg2, arg3, arg4);
            return ret;
        }, arguments); },
        __wbg_getItem_49556a3e59cfb688: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            const ret = arg1.getItem(getStringFromWasm0(arg2, arg3));
            var ptr1 = isLikeNone(ret) ? 0 : passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            var len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        }, arguments); },
        __wbg_getMappedRange_3ce27caf86e6ed36: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.getMappedRange(arg1, arg2);
            return ret;
        }, arguments); },
        __wbg_getModifierState_a7178f9f923ce424: function(arg0, arg1) {
            const ret = arg0.getModifierState(arg1);
            return ret;
        },
        __wbg_getOwnPropertyDescriptor_91249f9236d5b666: function(arg0, arg1) {
            const ret = Object.getOwnPropertyDescriptor(arg0, arg1);
            return ret;
        },
        __wbg_getPreferredCanvasFormat_ce577f5e197785a0: function(arg0, arg1) {
            const ret = arg1.getPreferredCanvasFormat();
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_getPropertyPriority_cb21d62a1712d17b: function(arg0, arg1, arg2, arg3) {
            const ret = arg1.getPropertyPriority(getStringFromWasm0(arg2, arg3));
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_getPropertyValue_c0aae8b8341401f1: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            const ret = arg1.getPropertyValue(getStringFromWasm0(arg2, arg3));
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        }, arguments); },
        __wbg_getRandomValues_07f3179f2d015362: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.getRandomValues(getArrayU8FromWasm0(arg1, arg2));
            return ret;
        }, arguments); },
        __wbg_getReader_fadcafe607253a67: function(arg0) {
            const ret = arg0.getReader();
            return ret;
        },
        __wbg_get_2080c49015e35254: function() { return handleError(function (arg0, arg1) {
            const ret = Reflect.get(arg0, arg1);
            return ret;
        }, arguments); },
        __wbg_get_635eea311fa1a291: function() { return handleError(function (arg0, arg1) {
            const ret = Reflect.get(arg0, arg1);
            return ret;
        }, arguments); },
        __wbg_get_d7176cfb76d71114: function(arg0, arg1) {
            const ret = arg0[arg1 >>> 0];
            return ret;
        },
        __wbg_get_unchecked_e6325ad374eff861: function(arg0, arg1) {
            const ret = arg0[arg1 >>> 0];
            return ret;
        },
        __wbg_gpuSummary_644c7ab922f70b9a: function(arg0, arg1) {
            const ret = gpuSummary(arg1);
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_hasAttribute_3f271bd99815d507: function(arg0, arg1, arg2) {
            const ret = arg0.hasAttribute(getStringFromWasm0(arg1, arg2));
            return ret;
        },
        __wbg_hasFocus_885aa7b7cb2eb167: function() { return handleError(function (arg0) {
            const ret = arg0.hasFocus();
            return ret;
        }, arguments); },
        __wbg_has_4893849f7bfec3df: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.has(getStringFromWasm0(arg1, arg2));
            return ret;
        }, arguments); },
        __wbg_hash_20c2dd23244d8e75: function() { return handleError(function (arg0, arg1) {
            const ret = arg1.hash;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        }, arguments); },
        __wbg_headers_5fc0106c076eb731: function(arg0) {
            const ret = arg0.headers;
            return ret;
        },
        __wbg_height_1ddf2a2de551d4aa: function(arg0) {
            const ret = arg0.height;
            return ret;
        },
        __wbg_height_4e985809fcad22ec: function(arg0) {
            const ret = arg0.height;
            return ret;
        },
        __wbg_height_a6466ebf29036658: function(arg0) {
            const ret = arg0.height;
            return ret;
        },
        __wbg_height_ac6f1c3f49c13fe2: function(arg0) {
            const ret = arg0.height;
            return ret;
        },
        __wbg_height_ce5f2b5901ba05ab: function(arg0) {
            const ret = arg0.height;
            return ret;
        },
        __wbg_hidden_34dfd3711ef53b31: function(arg0) {
            const ret = arg0.hidden;
            return ret;
        },
        __wbg_id_2aec05cae0b5abeb: function(arg0, arg1) {
            const ret = arg1.id;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_info_1f4a8e5286c6ceb2: function(arg0) {
            const ret = arg0.info;
            return ret;
        },
        __wbg_inlineSize_0be24bd91656e021: function(arg0) {
            const ret = arg0.inlineSize;
            return ret;
        },
        __wbg_innerHeight_63bad5524492f70a: function() { return handleError(function (arg0) {
            const ret = arg0.innerHeight;
            return ret;
        }, arguments); },
        __wbg_innerWidth_3bc249efddc56481: function() { return handleError(function (arg0) {
            const ret = arg0.innerWidth;
            return ret;
        }, arguments); },
        __wbg_insertBefore_10ab0c19b463c12b: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.insertBefore(arg1, arg2);
            return ret;
        }, arguments); },
        __wbg_instanceof_CanvasRenderingContext2d_72a60be8aaadecab: function(arg0) {
            let result;
            try {
                result = arg0 instanceof CanvasRenderingContext2D;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_instanceof_HtmlCanvasElement_89f280683e987b9e: function(arg0) {
            let result;
            try {
                result = arg0 instanceof HTMLCanvasElement;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_instanceof_HtmlElement_ea32ea7121e0a496: function(arg0) {
            let result;
            try {
                result = arg0 instanceof HTMLElement;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_instanceof_ImageBitmap_536fdba57df2c6ac: function(arg0) {
            let result;
            try {
                result = arg0 instanceof ImageBitmap;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_instanceof_OffscreenCanvasRenderingContext2d_a3c87a6b00a4bf2f: function(arg0) {
            let result;
            try {
                result = arg0 instanceof OffscreenCanvasRenderingContext2D;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_instanceof_OffscreenCanvas_fcf6ec01367f54ec: function(arg0) {
            let result;
            try {
                result = arg0 instanceof OffscreenCanvas;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_instanceof_Response_5b0b4f7f1daeae51: function(arg0) {
            let result;
            try {
                result = arg0 instanceof Response;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_instanceof_Uint8Array_d7aeb0dcb3108fea: function(arg0) {
            let result;
            try {
                result = arg0 instanceof Uint8Array;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_instanceof_Window_5cf453f5639aa1a2: function(arg0) {
            let result;
            try {
                result = arg0 instanceof Window;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_isArray_bcf1376d0d732d08: function(arg0) {
            const ret = Array.isArray(arg0);
            return ret;
        },
        __wbg_isConnected_c529655b02d009e7: function(arg0) {
            const ret = arg0.isConnected;
            return ret;
        },
        __wbg_isFallbackAdapter_17626b062789d9ab: function(arg0) {
            const ret = arg0.isFallbackAdapter;
            return ret;
        },
        __wbg_isIntersecting_ec9e594039aba037: function(arg0) {
            const ret = arg0.isIntersecting;
            return ret;
        },
        __wbg_is_2248ff2b575d60c7: function(arg0, arg1) {
            const ret = Object.is(arg0, arg1);
            return ret;
        },
        __wbg_iterator_e4c5e8f68ada7b58: function() {
            const ret = Symbol.iterator;
            return ret;
        },
        __wbg_key_76125a528069feff: function(arg0, arg1) {
            const ret = arg1.key;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_keys_105f5c0857898f84: function(arg0) {
            const ret = Object.keys(arg0);
            return ret;
        },
        __wbg_left_9df47701ff317a35: function(arg0) {
            const ret = arg0.left;
            return ret;
        },
        __wbg_length_186163212ffe79c3: function(arg0) {
            const ret = arg0.length;
            return ret;
        },
        __wbg_length_b03a0fabb109b1e9: function(arg0) {
            const ret = arg0.length;
            return ret;
        },
        __wbg_limits_1a7545086430e23d: function(arg0) {
            const ret = arg0.limits;
            return ret;
        },
        __wbg_limits_68041b9a867c3639: function(arg0) {
            const ret = arg0.limits;
            return ret;
        },
        __wbg_localStorage_6827cfe6db14a9f6: function() { return handleError(function (arg0) {
            const ret = arg0.localStorage;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        }, arguments); },
        __wbg_location_1c5fe5c54f34cfc2: function(arg0) {
            const ret = arg0.location;
            return ret;
        },
        __wbg_location_7320782274fc691b: function(arg0) {
            const ret = arg0.location;
            return ret;
        },
        __wbg_lost_43006b499514622c: function(arg0) {
            const ret = arg0.lost;
            return ret;
        },
        __wbg_mapAsync_4ac3c1b72faed684: function(arg0, arg1, arg2, arg3) {
            const ret = arg0.mapAsync(arg1 >>> 0, arg2, arg3);
            return ret;
        },
        __wbg_matchMedia_b53687d22ec43649: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.matchMedia(getStringFromWasm0(arg1, arg2));
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        }, arguments); },
        __wbg_matches_a47c420646498c64: function(arg0) {
            const ret = arg0.matches;
            return ret;
        },
        __wbg_measureRun_08ebd28ddcabf219: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9, arg10, arg11) {
            const ret = measureRun(getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4), arg5 !== 0, getStringFromWasm0(arg6, arg7), getArrayU32FromWasm0(arg8, arg9), getArrayU32FromWasm0(arg10, arg11));
            const ptr1 = passArrayF64ToWasm0(ret, wasm.__wbindgen_malloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_message_f9d3250492ca814f: function(arg0, arg1) {
            const ret = arg1.message;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_metaKey_33c588e07fd74724: function(arg0) {
            const ret = arg0.metaKey;
            return ret;
        },
        __wbg_metaKey_34b378e7ba352fd6: function(arg0) {
            const ret = arg0.metaKey;
            return ret;
        },
        __wbg_mount_6adc3207dcf38b89: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9, arg10) {
            const ret = mount(arg0, arg1, arg2 !== 0, arg3 !== 0, arg4 !== 0, getStringFromWasm0(arg5, arg6), arg7 !== 0, arg8 !== 0, arg9 !== 0, arg10);
            return ret;
        },
        __wbg_movementX_afc28e8e2f7045f9: function(arg0) {
            const ret = arg0.movementX;
            return ret;
        },
        __wbg_movementY_1edbf6740a40c7d6: function(arg0) {
            const ret = arg0.movementY;
            return ret;
        },
        __wbg_naturalHeight_fb7d27a9642e796c: function(arg0) {
            const ret = arg0.naturalHeight;
            return ret;
        },
        __wbg_naturalWidth_c3b5a9ac32cd185e: function(arg0) {
            const ret = arg0.naturalWidth;
            return ret;
        },
        __wbg_navigatorPlatformHint_313de732c19872ca: function(arg0) {
            const ret = navigatorPlatformHint();
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_navigator_c17f443a6fe5d38d: function(arg0) {
            const ret = arg0.navigator;
            return ret;
        },
        __wbg_new_13de428334042d26: function(arg0) {
            const ret = new Uint8Array(arg0);
            return ret;
        },
        __wbg_new_277c27c26f94cbc2: function() { return handleError(function () {
            const ret = new Headers();
            return ret;
        }, arguments); },
        __wbg_new_2bfd0f45e60518b1: function() { return handleError(function (arg0, arg1) {
            const ret = new OffscreenCanvas(arg0 >>> 0, arg1 >>> 0);
            return ret;
        }, arguments); },
        __wbg_new_37eb45aaf5eeb820: function() {
            const ret = new Array();
            return ret;
        },
        __wbg_new_5f28518387ad0e34: function() { return handleError(function () {
            const ret = new AbortController();
            return ret;
        }, arguments); },
        __wbg_new_787b9fb330d55d78: function(arg0, arg1) {
            const ret = new Error(getStringFromWasm0(arg0, arg1));
            return ret;
        },
        __wbg_new_b9daede95aa58c54: function() { return handleError(function (arg0) {
            const ret = new IntersectionObserver(arg0);
            return ret;
        }, arguments); },
        __wbg_new_ba40181b3f24ac80: function(arg0, arg1) {
            try {
                var state0 = {a: arg0, b: arg1};
                var cb0 = (arg0, arg1) => {
                    const a = state0.a;
                    state0.a = 0;
                    try {
                        return wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Function_fn_wasm_bindgen_80e9ebdc3c84bff7___JsValue_____wasm_bindgen_80e9ebdc3c84bff7___sys__Undefined___js_sys_f25226a494a96351___Function_fn_wasm_bindgen_80e9ebdc3c84bff7___JsValue_____wasm_bindgen_80e9ebdc3c84bff7___sys__Undefined_______true_(a, state0.b, arg0, arg1);
                    } finally {
                        state0.a = a;
                    }
                };
                const ret = new Promise(cb0);
                return ret;
            } finally {
                state0.a = 0;
            }
        },
        __wbg_new_bdf613c6b0b3d702: function() { return handleError(function (arg0) {
            const ret = new ResizeObserver(arg0);
            return ret;
        }, arguments); },
        __wbg_new_cd4348290afae586: function() {
            const ret = new Object();
            return ret;
        },
        __wbg_new_d2b929834da740d3: function() { return handleError(function () {
            const ret = new Image();
            return ret;
        }, arguments); },
        __wbg_new_from_slice_b8daf545a41c6aa0: function(arg0, arg1) {
            const ret = new Uint8Array(getArrayU8FromWasm0(arg0, arg1));
            return ret;
        },
        __wbg_new_with_byte_offset_and_length_3cd32055a417f095: function(arg0, arg1, arg2) {
            const ret = new Uint8Array(arg0, arg1 >>> 0, arg2 >>> 0);
            return ret;
        },
        __wbg_new_with_length_a3dc62dea6e2e158: function(arg0) {
            const ret = new Array(arg0 >>> 0);
            return ret;
        },
        __wbg_nextElementSibling_758a2a7370bec999: function(arg0) {
            const ret = arg0.nextElementSibling;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_nextIdle_6458816e5d480454: function(arg0) {
            const ret = nextIdle(arg0 >>> 0);
            return ret;
        },
        __wbg_next_178c1651c11432b3: function(arg0) {
            const ret = arg0.next;
            return ret;
        },
        __wbg_next_af5ac6a08bb0a717: function() { return handleError(function (arg0) {
            const ret = arg0.next();
            return ret;
        }, arguments); },
        __wbg_now_463ac581d2fc7ea3: function() {
            const ret = Date.now();
            return ret;
        },
        __wbg_now_84a521bf135ffa6d: function() {
            const ret = performance.now();
            return ret;
        },
        __wbg_objectUrl_bbb0535859ecd86f: function(arg0, arg1, arg2, arg3, arg4) {
            const ret = objectUrl(getArrayU8FromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4));
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_observe_0bd2cd721b4e32da: function(arg0, arg1) {
            arg0.observe(arg1);
        },
        __wbg_observe_1c390aab39e98a11: function(arg0, arg1) {
            arg0.observe(arg1);
        },
        __wbg_observe_2ffc8a70dc1147d1: function(arg0, arg1, arg2) {
            arg0.observe(arg1, arg2);
        },
        __wbg_of_41bbc931cc6fa107: function(arg0, arg1, arg2, arg3) {
            const ret = Array.of(arg0, arg1, arg2, arg3);
            return ret;
        },
        __wbg_of_4cc373bef1f715a4: function(arg0, arg1, arg2) {
            const ret = Array.of(arg0, arg1, arg2);
            return ret;
        },
        __wbg_offsetX_af1a246a94b64ea4: function(arg0) {
            const ret = arg0.offsetX;
            return ret;
        },
        __wbg_offsetY_a027f828aac7dce9: function(arg0) {
            const ret = arg0.offsetY;
            return ret;
        },
        __wbg_ok_670a05555db5f713: function(arg0) {
            const ret = arg0.ok;
            return ret;
        },
        __wbg_onSubmittedWorkDone_16fd8e484f1e4b13: function(arg0) {
            const ret = arg0.onSubmittedWorkDone();
            return ret;
        },
        __wbg_openFilePicker_19ba481df19d0f7f: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9, arg10) {
            openFilePicker(arg0, arg1, getStringFromWasm0(arg2, arg3), arg4 !== 0, getStringFromWasm0(arg5, arg6), getStringFromWasm0(arg7, arg8), getStringFromWasm0(arg9, arg10));
        },
        __wbg_openLink_90813cc275e7911a: function() { return handleError(function (arg0, arg1) {
            const ret = openLink(getStringFromWasm0(arg0, arg1));
            return ret;
        }, arguments); },
        __wbg_ownerDocument_adefd47fd596fe80: function(arg0) {
            const ret = arg0.ownerDocument;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_parentNode_fe15bcc26df42856: function(arg0) {
            const ret = arg0.parentNode;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_pastedImage_e80ec859ca769158: function(arg0, arg1) {
            const ret = pastedImage(arg0, arg1 >>> 0);
            return ret;
        },
        __wbg_pathname_19fb9627ab2b1180: function() { return handleError(function (arg0, arg1) {
            const ret = arg1.pathname;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        }, arguments); },
        __wbg_persisted_2a67f0a292f7f102: function(arg0) {
            const ret = arg0.persisted;
            return ret;
        },
        __wbg_pickedFile_edc3e2d0829fea66: function(arg0) {
            const ret = pickedFile(arg0 >>> 0);
            return ret;
        },
        __wbg_pointerId_79742963a7afa662: function(arg0) {
            const ret = arg0.pointerId;
            return ret;
        },
        __wbg_pointerType_b3b458b1946639b1: function(arg0) {
            const ret = arg0.pointerType;
            return ret;
        },
        __wbg_popErrorScope_d0c9965b41963d3a: function(arg0) {
            const ret = arg0.popErrorScope();
            return ret;
        },
        __wbg_popGroupScope_f24b0fbc344ec62c: function(arg0, arg1) {
            const ret = popGroupScope(arg0, arg1 !== 0);
            return ret;
        },
        __wbg_pressure_7f8a77640ff8cf66: function(arg0) {
            const ret = arg0.pressure;
            return ret;
        },
        __wbg_preventDefault_cfb06b02e7406899: function(arg0) {
            arg0.preventDefault();
        },
        __wbg_printHtml_25b949085abadae2: function() { return handleError(function (arg0, arg1) {
            const ret = printHtml(getStringFromWasm0(arg0, arg1));
            return ret;
        }, arguments); },
        __wbg_printPdf_925d0e5f9a338823: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            const ret = printPdf(getArrayU8FromWasm0(arg0, arg1), getStringFromWasm0(arg2, arg3));
            return ret;
        }, arguments); },
        __wbg_printRgbaPages_9e2cc00c67c7a443: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4, arg5) {
            const ret = printRgbaPages(arg0, arg1, getStringFromWasm0(arg2, arg3), getStringFromWasm0(arg4, arg5));
            return ret;
        }, arguments); },
        __wbg_probeWebGpuCanvas_5cbcd2b1c7564e4b: function(arg0, arg1, arg2, arg3, arg4, arg5) {
            const ret = probeWebGpuCanvas(arg0, arg1, arg2 >>> 0, arg3 >>> 0, arg4 !== 0, arg5 !== 0);
            return ret;
        },
        __wbg_prototype_47ff1a987c21c6e5: function() {
            const ret = ResizeObserverEntry.prototype;
            return ret;
        },
        __wbg_prototypesetcall_13162965d1fe7aa3: function(arg0, arg1, arg2) {
            Uint8Array.prototype.set.call(getArrayU8FromWasm0(arg0, arg1), arg2);
        },
        __wbg_pushErrorScope_602810f327316dd7: function(arg0, arg1) {
            arg0.pushErrorScope(arg1);
        },
        __wbg_pushUrl_8bebe74bd7508914: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = pushUrl(getStringFromWasm0(arg1, arg2));
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        }, arguments); },
        __wbg_push_c9f4893fc209f768: function(arg0, arg1) {
            const ret = arg0.push(arg1);
            return ret;
        },
        __wbg_putRgbaStrip_8637ef8004bcf81d: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7) {
            const ret = putRgbaStrip(arg0, arg1, getArrayU8FromWasm0(arg2, arg3), arg4 >>> 0, arg5 >>> 0, arg6 >>> 0, arg7 >>> 0);
            return ret;
        }, arguments); },
        __wbg_querySelector_72201b7c62dc196b: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.querySelector(getStringFromWasm0(arg1, arg2));
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        }, arguments); },
        __wbg_queueMicrotask_1e8503a8a690f0a3: function(arg0) {
            const ret = arg0.queueMicrotask;
            return ret;
        },
        __wbg_queueMicrotask_4a1a4d8dd332373b: function(arg0) {
            queueMicrotask(arg0);
        },
        __wbg_queueMicrotask_dafde2da3ffcbaa1: function(arg0, arg1) {
            arg0.queueMicrotask(arg1);
        },
        __wbg_queueWriteTexture_3bb47fa6abc3805c: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9, arg10, arg11, arg12, arg13, arg14, arg15) {
            queueWriteTexture(arg0, arg1, arg2 >>> 0, arg3 >>> 0, arg4 >>> 0, arg5 >>> 0, arg6, arg7, arg8, arg9 !== 0, arg10 >>> 0, arg11 !== 0, arg12 >>> 0, arg13 >>> 0, arg14 >>> 0, arg15 >>> 0);
        },
        __wbg_queue_248a7bf40edbc345: function(arg0) {
            const ret = arg0.queue;
            return ret;
        },
        __wbg_random_df36b90cd78a7d54: function() {
            const ret = Math.random();
            return ret;
        },
        __wbg_rangeReady_4e8e30f276cd3f2d: function(arg0, arg1, arg2, arg3) {
            const ret = rangeReady(arg0, arg1, arg2 >>> 0, arg3 >>> 0);
            return ret;
        },
        __wbg_rasterizeBatch_c5aaa76cd1c68608: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9, arg10, arg11) {
            const ret = rasterizeBatch(getStringFromWasm0(arg1, arg2), arg3 !== 0, getStringFromWasm0(arg4, arg5), getStringFromWasm0(arg6, arg7), getArrayU32FromWasm0(arg8, arg9), getArrayF64FromWasm0(arg10, arg11));
            const ptr1 = passArray8ToWasm0(ret, wasm.__wbindgen_malloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_rasterize_c6130fca817e74b0: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8) {
            const ret = rasterize(getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4), arg5 !== 0, getStringFromWasm0(arg6, arg7), arg8);
            const ptr1 = passArray8ToWasm0(ret, wasm.__wbindgen_malloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_readBitmapRgba_79b731b3356fcc2d: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = readBitmapRgba(arg0 >>> 0, arg1 >>> 0, arg2 >>> 0);
            return ret;
        }, arguments); },
        __wbg_readClipboard_4284579703c0977c: function(arg0, arg1, arg2) {
            const ret = readClipboard(arg0 !== 0, arg1 !== 0, arg2 >>> 0);
            return ret;
        },
        __wbg_readPickedFileRange_36eb6279d0e90545: function(arg0, arg1, arg2) {
            const ret = readPickedFileRange(arg0 >>> 0, arg1, arg2);
            return ret;
        },
        __wbg_readPickedFile_bb902bade9ce9c76: function(arg0) {
            const ret = readPickedFile(arg0 >>> 0);
            return ret;
        },
        __wbg_readWebFile_76fd455089aed8b9: function(arg0, arg1) {
            const ret = readWebFile(arg0 >>> 0, arg1 >>> 0);
            return ret;
        },
        __wbg_read_e3bea75dace70752: function(arg0) {
            const ret = arg0.read();
            return ret;
        },
        __wbg_reason_fef4fd0582528a81: function(arg0, arg1) {
            const ret = arg1.reason;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_reject_334b730b3c00849b: function(arg0) {
            const ret = Promise.reject(arg0);
            return ret;
        },
        __wbg_releasePickedFile_9a285ca7ec881ad5: function(arg0) {
            releasePickedFile(arg0 >>> 0);
        },
        __wbg_releaseWebFile_0304e71e12199434: function(arg0) {
            releaseWebFile(arg0 >>> 0);
        },
        __wbg_reload_a46804ad57f539bf: function() { return handleError(function (arg0) {
            arg0.reload();
        }, arguments); },
        __wbg_removeAttribute_735f25a801a701e1: function() { return handleError(function (arg0, arg1, arg2) {
            arg0.removeAttribute(getStringFromWasm0(arg1, arg2));
        }, arguments); },
        __wbg_removeEventListener_4e20bd5fac3de092: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            arg0.removeEventListener(getStringFromWasm0(arg1, arg2), arg3);
        }, arguments); },
        __wbg_removeListener_5bad3b754268452a: function() { return handleError(function (arg0, arg1) {
            arg0.removeListener(arg1);
        }, arguments); },
        __wbg_removeProperty_24e2a492b137f2d7: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            const ret = arg1.removeProperty(getStringFromWasm0(arg2, arg3));
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        }, arguments); },
        __wbg_remove_8228e91d7ddbc755: function(arg0) {
            arg0.remove();
        },
        __wbg_repeat_f86675ce521ba584: function(arg0) {
            const ret = arg0.repeat;
            return ret;
        },
        __wbg_replaceUrl_67439acf5fb0a91e: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = replaceUrl(getStringFromWasm0(arg1, arg2));
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        }, arguments); },
        __wbg_requestAdapter_7d4d2c60502a958c: function(arg0, arg1) {
            const ret = arg0.requestAdapter(arg1);
            return ret;
        },
        __wbg_requestDevice_f5660a4b4cdbf19f: function(arg0, arg1) {
            const ret = arg0.requestDevice(arg1);
            return ret;
        },
        __wbg_requestFullscreen_beaad5c2d16558f3: function() { return handleError(function (arg0) {
            arg0.requestFullscreen();
        }, arguments); },
        __wbg_resolveLink_91450c57660bd559: function() { return handleError(function (arg0, arg1) {
            const ret = resolveLink(getStringFromWasm0(arg0, arg1));
            return ret;
        }, arguments); },
        __wbg_resolveUrl_2ce132e8175ae09d: function(arg0, arg1, arg2, arg3, arg4) {
            const ret = resolveUrl(getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4));
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_resolve_dbf78ab4942478b0: function(arg0) {
            const ret = Promise.resolve(arg0);
            return ret;
        },
        __wbg_revokeObjectURL_52940372bc4245cf: function() { return handleError(function (arg0, arg1) {
            URL.revokeObjectURL(getStringFromWasm0(arg0, arg1));
        }, arguments); },
        __wbg_revokeUrl_79a1e975065167a6: function(arg0, arg1) {
            revokeUrl(getStringFromWasm0(arg0, arg1));
        },
        __wbg_scheduleA11yIdle_3d624258a90253e3: function(arg0, arg1, arg2) {
            scheduleA11yIdle(arg0, arg1 >>> 0, arg2 >>> 0);
        },
        __wbg_scheduleA11y_c44c98d8001f46d3: function(arg0, arg1, arg2) {
            scheduleA11y(arg0, arg1 >>> 0, arg2 >>> 0);
        },
        __wbg_scheduleIdleTask_9c7906c71dff73b9: function(arg0, arg1, arg2) {
            const ret = scheduleIdleTask(arg0, arg1 >>> 0, arg2 >>> 0);
            return ret;
        },
        __wbg_scheduleTouchHoldConfirm_4e432dbaca04ba1d: function(arg0, arg1) {
            scheduleTouchHoldConfirm(arg0, arg1 >>> 0);
        },
        __wbg_setAttribute_f75317b2b5cabfb4: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4) {
            arg0.setAttribute(getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4));
        }, arguments); },
        __wbg_setBindGroup_9ff162400c3b90d4: function(arg0, arg1, arg2) {
            arg0.setBindGroup(arg1 >>> 0, arg2);
        },
        __wbg_setBindGroup_ae547c2c2c686474: function(arg0, arg1, arg2, arg3, arg4, arg5) {
            arg0.setBindGroup(arg1 >>> 0, arg2, arg3, arg4 >>> 0, arg5 >>> 0);
        },
        __wbg_setConfirmLeave_4ab64f246bd89770: function(arg0, arg1) {
            setConfirmLeave(arg0, arg1 !== 0);
        },
        __wbg_setCursor_8b30347408ad2742: function(arg0, arg1, arg2) {
            setCursor(arg0, getStringFromWasm0(arg1, arg2));
        },
        __wbg_setFullScreen_8c62fe9bee48769e: function(arg0, arg1) {
            setFullScreen(arg0, arg1 !== 0);
        },
        __wbg_setItem_cfa3cb31f271776a: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4) {
            arg0.setItem(getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4));
        }, arguments); },
        __wbg_setPipeline_8f5da4654c6b5605: function(arg0, arg1) {
            arg0.setPipeline(arg1);
        },
        __wbg_setPointerCapture_49f83ce093912db8: function() { return handleError(function (arg0, arg1) {
            arg0.setPointerCapture(arg1);
        }, arguments); },
        __wbg_setProperty_3fe74e09d53acb0b: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4) {
            arg0.setProperty(getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4));
        }, arguments); },
        __wbg_setProperty_77a877e82d9b6a00: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4, arg5, arg6) {
            arg0.setProperty(getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4), getStringFromWasm0(arg5, arg6));
        }, arguments); },
        __wbg_setScissorRect_aa8a98b8d7652048: function(arg0, arg1, arg2, arg3, arg4) {
            arg0.setScissorRect(arg1 >>> 0, arg2 >>> 0, arg3 >>> 0, arg4 >>> 0);
        },
        __wbg_setTimeout_9ef22b48643bd7de: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.setTimeout(arg1, arg2);
            return ret;
        }, arguments); },
        __wbg_setVertexBuffer_6eeeb0910c4975ae: function(arg0, arg1, arg2, arg3, arg4) {
            arg0.setVertexBuffer(arg1 >>> 0, arg2, arg3, arg4);
        },
        __wbg_setViewport_71a7a8431fa0c03b: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6) {
            arg0.setViewport(arg1, arg2, arg3, arg4, arg5, arg6);
        },
        __wbg_set_2793479888329cb6: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = Reflect.set(arg0, arg1, arg2);
            return ret;
        }, arguments); },
        __wbg_set_bcb0ec2400cfa22e: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4) {
            arg0.set(getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4));
        }, arguments); },
        __wbg_set_box_fc386a28d2eedbf8: function(arg0, arg1) {
            arg0.box = __wbindgen_enum_ResizeObserverBoxOptions[arg1];
        },
        __wbg_set_cache_7a23201e29cbd632: function(arg0, arg1) {
            arg0.cache = __wbindgen_enum_RequestCache[arg1];
        },
        __wbg_set_cssText_8173aee29f6fd75f: function(arg0, arg1, arg2) {
            arg0.cssText = getStringFromWasm0(arg1, arg2);
        },
        __wbg_set_d2d33b52458e984a: function(arg0, arg1, arg2) {
            arg0[arg1 >>> 0] = arg2;
        },
        __wbg_set_feb3714f475485ba: function(arg0, arg1, arg2) {
            arg0.set(getArrayU8FromWasm0(arg1, arg2));
        },
        __wbg_set_headers_6d75a7df4eb22716: function(arg0, arg1) {
            arg0.headers = arg1;
        },
        __wbg_set_height_ae0610d318c3428c: function(arg0, arg1) {
            arg0.height = arg1 >>> 0;
        },
        __wbg_set_height_ae24c2f7d580ae0a: function(arg0, arg1) {
            arg0.height = arg1 >>> 0;
        },
        __wbg_set_imageSmoothingEnabled_80eb6ec9c323bf88: function(arg0, arg1) {
            arg0.imageSmoothingEnabled = arg1 !== 0;
        },
        __wbg_set_redirect_a95a432ab7d10765: function(arg0, arg1) {
            arg0.redirect = __wbindgen_enum_RequestRedirect[arg1];
        },
        __wbg_set_signal_0b2eee78907e5ba7: function(arg0, arg1) {
            arg0.signal = arg1;
        },
        __wbg_set_src_da602cd25f3603f8: function(arg0, arg1, arg2) {
            arg0.src = getStringFromWasm0(arg1, arg2);
        },
        __wbg_set_textContent_0177b2a6d9293c2c: function(arg0, arg1, arg2) {
            arg0.textContent = arg1 === 0 ? undefined : getStringFromWasm0(arg1, arg2);
        },
        __wbg_set_title_7c9f7c08b10ea16a: function(arg0, arg1, arg2) {
            arg0.title = getStringFromWasm0(arg1, arg2);
        },
        __wbg_set_width_5f89a551b5472887: function(arg0, arg1) {
            arg0.width = arg1 >>> 0;
        },
        __wbg_set_width_eb3001e1dcabb909: function(arg0, arg1) {
            arg0.width = arg1 >>> 0;
        },
        __wbg_settleRange_d6beb3fc7a28da3a: function(arg0, arg1, arg2, arg3) {
            const ret = settleRange(arg0, arg1 >>> 0, arg2 >>> 0, arg3);
            return ret;
        },
        __wbg_shadowRoot_323c1b033586f41b: function(arg0) {
            const ret = arg0.shadowRoot;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_shiftKey_6a84be2563ae8a55: function(arg0) {
            const ret = arg0.shiftKey;
            return ret;
        },
        __wbg_shiftKey_a6ce93ef743d5834: function(arg0) {
            const ret = arg0.shiftKey;
            return ret;
        },
        __wbg_showMenu_4d054c5c8f1a9482: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6) {
            showMenu(arg0, getStringFromWasm0(arg1, arg2), arg3, arg4, arg5, arg6 !== 0);
        },
        __wbg_signal_fac908876f45725d: function(arg0) {
            const ret = arg0.signal;
            return ret;
        },
        __wbg_static_accessor_GLOBAL_THIS_003ee833af9699fc: function() {
            const ret = typeof globalThis === 'undefined' ? undefined : globalThis;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_static_accessor_GLOBAL_e4293fb22cbe77da: function() {
            const ret = typeof global === 'undefined' ? undefined : global;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_static_accessor_MODULE_URL_e926133743ec3029: function(arg0) {
            const ret = import.meta.url;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_static_accessor_SELF_53bb20457401453d: function() {
            const ret = typeof self === 'undefined' ? undefined : self;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_static_accessor_WINDOW_b5e0810bfecb7feb: function() {
            const ret = typeof window === 'undefined' ? undefined : window;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_status_cb85b6c8d1769fa1: function(arg0) {
            const ret = arg0.status;
            return ret;
        },
        __wbg_styleInlineCanvas_e7ddd9439341d3f5: function(arg0, arg1, arg2) {
            styleInlineCanvas(arg0, arg1, arg2 !== 0);
        },
        __wbg_style_f499e599ac70277f: function(arg0) {
            const ret = arg0.style;
            return ret;
        },
        __wbg_submit_dd14b8d09c31a9a0: function(arg0, arg1) {
            arg0.submit(arg1);
        },
        __wbg_syncA11y_f976661038f2f696: function(arg0, arg1, arg2) {
            syncA11y(arg0, getStringFromWasm0(arg1, arg2));
        },
        __wbg_syncAutoscroll_0e561f71f2b394a1: function(arg0, arg1) {
            syncAutoscroll(arg0, arg1 !== 0);
        },
        __wbg_syncClickThrough_98c5221f67e7a8dc: function(arg0, arg1, arg2, arg3) {
            syncClickThrough(arg0, arg1 !== 0, getArrayF32FromWasm0(arg2, arg3));
        },
        __wbg_syncCopy_639f01b67667bb39: function(arg0, arg1, arg2) {
            syncCopy(arg0, getStringFromWasm0(arg1, arg2));
        },
        __wbg_syncDropClaimed_851bf840eee40fbe: function(arg0, arg1) {
            syncDropClaimed(arg0, arg1 !== 0);
        },
        __wbg_syncDrop_0a68fc9fa43a7516: function(arg0, arg1, arg2) {
            syncDrop(arg0, getStringFromWasm0(arg1, arg2));
        },
        __wbg_syncFamilies_319ebe19fce99867: function(arg0, arg1, arg2, arg3, arg4) {
            syncFamilies(arg0, getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4));
        },
        __wbg_syncFieldCopy_4e6d5002c504a638: function(arg0, arg1, arg2) {
            syncFieldCopy(arg0, getStringFromWasm0(arg1, arg2));
        },
        __wbg_syncGesture_9aab2862d14bea6d: function(arg0, arg1) {
            syncGesture(arg0, arg1 !== 0);
        },
        __wbg_syncInhibitShortcuts_0a5f41f8e792698f: function(arg0, arg1) {
            syncInhibitShortcuts(arg0, arg1 !== 0);
        },
        __wbg_syncKeepAwake_7d5c6636bd50452b: function(arg0, arg1) {
            syncKeepAwake(arg0, arg1 !== 0);
        },
        __wbg_syncKey_6a2f99200e321c75: function(arg0, arg1) {
            syncKey(arg0, arg1 !== 0);
        },
        __wbg_syncLocation_1e931f3dec849ec4: function(arg0) {
            const ret = syncLocation();
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_syncMediaKeys_e677d757136b4ebd: function(arg0, arg1) {
            syncMediaKeys(arg0, arg1 !== 0);
        },
        __wbg_syncNativeViews_2b35dbf9cf3f4d60: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9) {
            syncNativeViews(arg0, arg1, arg2 !== 0, getArrayF64FromWasm0(arg3, arg4), getStringFromWasm0(arg5, arg6), arg7 !== 0, getStringFromWasm0(arg8, arg9));
        },
        __wbg_syncPage_255216731e11b39b: function(arg0, arg1, arg2) {
            syncPage(arg0, arg1, arg2 !== 0);
        },
        __wbg_syncRuneFocus_efc5d482f60b8b29: function(arg0, arg1) {
            syncRuneFocus(arg0, arg1 !== 0);
        },
        __wbg_syncScrollX_98912b212823c8fa: function(arg0, arg1, arg2, arg3, arg4) {
            syncScrollX(arg0, getStringFromWasm0(arg1, arg2), arg3, arg4 !== 0);
        },
        __wbg_syncSecondary_dc89068317fd9f3f: function(arg0, arg1, arg2) {
            syncSecondary(arg0, getStringFromWasm0(arg1, arg2));
        },
        __wbg_syncTouchHandles_494e74efcabd649f: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9) {
            syncTouchHandles(arg0, arg1 !== 0, arg2, arg3, arg4, arg5 !== 0, arg6, arg7, arg8, arg9 !== 0);
        },
        __wbg_syncVisualViewport_23994c758a24e8bf: function(arg0, arg1, arg2, arg3, arg4, arg5) {
            syncVisualViewport(arg0, arg1, arg2, arg3, arg4 !== 0, arg5 !== 0);
        },
        __wbg_syncWebImages_57811abfc22b8374: function(arg0, arg1, arg2) {
            syncWebImages(arg0, getStringFromWasm0(arg1, arg2));
        },
        __wbg_syncWheel_54c9e9eea0145797: function(arg0, arg1) {
            syncWheel(arg0, arg1 !== 0);
        },
        __wbg_sync_ccfcca08740032c7: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7, arg8, arg9, arg10, arg11, arg12, arg13, arg14, arg15, arg16, arg17, arg18, arg19, arg20, arg21, arg22, arg23, arg24, arg25, arg26, arg27, arg28, arg29, arg30) {
            sync(arg0, getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4), arg5 >>> 0, arg6 >>> 0, arg7 >>> 0, arg8 !== 0, arg9 !== 0, getStringFromWasm0(arg10, arg11), getStringFromWasm0(arg12, arg13), getStringFromWasm0(arg14, arg15), arg16 !== 0, getStringFromWasm0(arg17, arg18), getStringFromWasm0(arg19, arg20), getStringFromWasm0(arg21, arg22), arg23 !== 0, getStringFromWasm0(arg24, arg25), getStringFromWasm0(arg26, arg27), getStringFromWasm0(arg28, arg29), arg30 !== 0);
        },
        __wbg_systemHourCycle_9aa9a204f3dc839f: function(arg0) {
            const ret = systemHourCycle();
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_takePointerTelemetry_e287bc446c8c80f3: function(arg0, arg1, arg2, arg3) {
            const ret = takePointerTelemetry(arg0, arg1 !== 0, getArrayF64FromWasm0(arg2, arg3));
            return ret;
        },
        __wbg_takeTouchTelemetry_0aa1f30c3d33fa0e: function(arg0, arg1, arg2, arg3, arg4) {
            const ret = takeTouchTelemetry(arg0, arg1, getArrayF64FromWasm0(arg2, arg3), arg4);
            return ret;
        },
        __wbg_takeWebGesture_1b26513f25076211: function(arg0, arg1, arg2) {
            const ret = takeWebGesture(arg0, getArrayF64FromWasm0(arg1, arg2));
            return ret;
        },
        __wbg_takeWheelMeta_8bf82cfbeeb35a57: function(arg0, arg1, arg2, arg3, arg4) {
            const ret = takeWheelMeta(arg0, arg1, arg2, getArrayF64FromWasm0(arg3, arg4));
            return ret;
        },
        __wbg_text_5240eb2c41de8292: function() { return handleError(function (arg0) {
            const ret = arg0.text();
            return ret;
        }, arguments); },
        __wbg_then_656f253a5dd7d8ea: function(arg0, arg1, arg2) {
            const ret = arg0.then(arg1, arg2);
            return ret;
        },
        __wbg_then_e3f7f2d365708be8: function(arg0, arg1) {
            const ret = arg0.then(arg1);
            return ret;
        },
        __wbg_title_197eec64ce56dd78: function(arg0, arg1) {
            const ret = arg1.title;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_top_2d45cda4e060d8bf: function(arg0) {
            const ret = arg0.top;
            return ret;
        },
        __wbg_type_c93f3ee8b7eb4f89: function(arg0, arg1) {
            const ret = arg1.type;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_unconfigure_b348f3da90ffadb3: function() { return handleError(function (arg0) {
            arg0.unconfigure();
        }, arguments); },
        __wbg_unmap_3d3bcbf598a13992: function(arg0) {
            arg0.unmap();
        },
        __wbg_unobserve_fff2444f7a490382: function(arg0, arg1) {
            arg0.unobserve(arg1);
        },
        __wbg_uploadGlRects_a50ff1450f777af7: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4, arg5, arg6, arg7) {
            const ret = uploadGlRects(arg0, getArrayU8FromWasm0(arg1, arg2), arg3 >>> 0, arg4 >>> 0, getArrayU32FromWasm0(arg5, arg6), arg7 !== 0);
            return ret;
        }, arguments); },
        __wbg_userAgentData_b791644f675077a3: function(arg0) {
            const ret = arg0.userAgentData;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_userAgent_a20b4771d027eeaa: function() { return handleError(function (arg0, arg1) {
            const ret = arg1.userAgent;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        }, arguments); },
        __wbg_value_e0f328965e184931: function(arg0) {
            const ret = arg0.value;
            return ret;
        },
        __wbg_vendor_817b2fdcd4a51f6d: function(arg0, arg1) {
            const ret = arg1.vendor;
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_viewport_40277e7f750fd894: function(arg0, arg1, arg2) {
            const ret = viewport(arg0, arg1, arg2 !== 0);
            return ret;
        },
        __wbg_visibilityState_b1951b0d978d7cf3: function(arg0) {
            const ret = arg0.visibilityState;
            return (__wbindgen_enum_VisibilityState.indexOf(ret) + 1 || 3) - 1;
        },
        __wbg_warn_228ff2257384d295: function(arg0) {
            console.warn(arg0);
        },
        __wbg_warn_42702744b2284b6f: function(arg0, arg1) {
            console.warn(arg0, arg1);
        },
        __wbg_watchGpu_3f73ea73b1f63a93: function(arg0, arg1, arg2, arg3) {
            const ret = watchGpu(arg0, arg1, arg2, arg3 !== 0);
            return ret;
        },
        __wbg_watchWebglContext_c38fbeb1181f94c8: function(arg0, arg1, arg2, arg3) {
            const ret = watchWebglContext(arg0, arg1 !== 0, arg2, arg3);
            return ret;
        },
        __wbg_webFile_568e3b6776906a4b: function(arg0) {
            const ret = webFile(arg0 >>> 0);
            return ret;
        },
        __wbg_width_000813f5f73b7341: function(arg0) {
            const ret = arg0.width;
            return ret;
        },
        __wbg_width_b81b030bc60498d5: function(arg0) {
            const ret = arg0.width;
            return ret;
        },
        __wbg_width_babc5dc7654771b1: function(arg0) {
            const ret = arg0.width;
            return ret;
        },
        __wbg_width_ca30e7651d52780d: function(arg0) {
            const ret = arg0.width;
            return ret;
        },
        __wbg_width_d3c8d417d821d2fd: function(arg0) {
            const ret = arg0.width;
            return ret;
        },
        __wbg_wordBounds_118ccf0fa689db93: function(arg0, arg1, arg2, arg3, arg4) {
            const ret = wordBounds(getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4));
            const ptr1 = passArray32ToWasm0(ret, wasm.__wbindgen_malloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg_writeBuffer_a6f6d49e43008793: function(arg0, arg1, arg2, arg3, arg4, arg5) {
            arg0.writeBuffer(arg1, arg2, arg3, arg4, arg5);
        },
        __wbg_writeClipboardImage_439596259a8fc262: function(arg0, arg1, arg2) {
            const ret = writeClipboardImage(arg0, arg1, arg2 >>> 0);
            return ret;
        },
        __wbg_writeClipboard_e5a04e6647d0c46b: function(arg0, arg1, arg2, arg3, arg4, arg5) {
            const ret = writeClipboard(getStringFromWasm0(arg0, arg1), getStringFromWasm0(arg2, arg3), getArrayU8FromWasm0(arg4, arg5));
            return ret;
        },
        __wbg_writePickedFile_25ebd7678105e9d3: function(arg0, arg1) {
            const ret = writePickedFile(arg0 >>> 0, arg1);
            return ret;
        },
        __wbindgen_generic_0000000000000001: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [Boolean], shim_idx: 1858, ret: Externref, inner_ret: Some(Externref) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___bool__wasm_bindgen_80e9ebdc3c84bff7___JsValue__true_);
            return ret;
        },
        __wbindgen_generic_0000000000000002: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [Boolean], shim_idx: 776, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___bool______true_);
            return ret;
        },
        __wbindgen_generic_0000000000000003: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [Externref], shim_idx: 3779, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___rune_gpu_ab6e7d5478b66a2b___webgpu__bindings__GpuUncapturedErrorEvent______true_);
            return ret;
        },
        __wbindgen_generic_0000000000000004: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [Externref], shim_idx: 4149, ret: Result(Unit), inner_ret: Some(Result(Unit)) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___wasm_bindgen_80e9ebdc3c84bff7___JsValue__core_37ee0ce0c4cd57d5___result__Result_____wasm_bindgen_80e9ebdc3c84bff7___JsError___true_);
            return ret;
        },
        __wbindgen_generic_0000000000000005: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [NamedExternref("Array<any>"), NamedExternref("ResizeObserver")], shim_idx: 4013, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array__web_sys_4e03966291612186___features__gen_ResizeObserver__ResizeObserver______true_);
            return ret;
        },
        __wbindgen_generic_0000000000000006: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [NamedExternref("Array<any>")], shim_idx: 4012, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true_);
            return ret;
        },
        __wbindgen_generic_0000000000000007: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [NamedExternref("Event")], shim_idx: 4012, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__13);
            return ret;
        },
        __wbindgen_generic_0000000000000008: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [NamedExternref("FocusEvent")], shim_idx: 4012, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__14);
            return ret;
        },
        __wbindgen_generic_0000000000000009: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [NamedExternref("KeyboardEvent")], shim_idx: 4012, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__15);
            return ret;
        },
        __wbindgen_generic_000000000000000a: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [NamedExternref("PageTransitionEvent")], shim_idx: 4012, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__16);
            return ret;
        },
        __wbindgen_generic_000000000000000b: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [NamedExternref("PointerEvent")], shim_idx: 4012, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__17);
            return ret;
        },
        __wbindgen_generic_000000000000000c: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [NamedExternref("WheelEvent")], shim_idx: 4012, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__18);
            return ret;
        },
        __wbindgen_generic_000000000000000d: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [String, Boolean], shim_idx: 778, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__bool______true_);
            return ret;
        },
        __wbindgen_generic_000000000000000e: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [String, F32, F32, F32], shim_idx: 779, ret: Vector(U32), inner_ret: Some(Vector(U32)) }, mutable: false }) -> Externref`.
            const ret = makeClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__f32__f32__f32__alloc_42d2b33bd937efdb___vec__Vec_u32___true_);
            return ret;
        },
        __wbindgen_generic_000000000000000f: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [String, String], shim_idx: 777, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__alloc_42d2b33bd937efdb___string__String______true_);
            return ret;
        },
        __wbindgen_generic_0000000000000010: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [String], shim_idx: 1857, ret: Boolean, inner_ret: Some(Boolean) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__bool__true_);
            return ret;
        },
        __wbindgen_generic_0000000000000011: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [String], shim_idx: 775, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String______true_);
            return ret;
        },
        __wbindgen_generic_0000000000000012: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [U8, U32, F32, F32], shim_idx: 780, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___u8__u32__f32__f32______true_);
            return ret;
        },
        __wbindgen_generic_0000000000000013: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [], shim_idx: 4117, ret: Unit, inner_ret: Some(Unit) }, mutable: true }) -> Externref`.
            const ret = makeMutClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke_______true__1_);
            return ret;
        },
        __wbindgen_generic_0000000000000014: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [], shim_idx: 9, ret: Unit, inner_ret: Some(Unit) }, mutable: false }) -> Externref`.
            const ret = makeClosure(arg0, arg1, wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke_______true_);
            return ret;
        },
        __wbindgen_generic_0000000000000015: function(arg0) {
            // Cast intrinsic for `F64 -> Externref`.
            const ret = arg0;
            return ret;
        },
        __wbindgen_generic_0000000000000016: function(arg0, arg1) {
            // Cast intrinsic for `Ref(Slice(U32)) -> NamedExternref("Uint32Array")`.
            const ret = getArrayU32FromWasm0(arg0, arg1);
            return ret;
        },
        __wbindgen_generic_0000000000000017: function(arg0, arg1) {
            // Cast intrinsic for `Ref(Slice(U8)) -> NamedExternref("Uint8Array")`.
            const ret = getArrayU8FromWasm0(arg0, arg1);
            return ret;
        },
        __wbindgen_generic_0000000000000018: function(arg0, arg1) {
            // Cast intrinsic for `Ref(String) -> Externref`.
            const ret = getStringFromWasm0(arg0, arg1);
            return ret;
        },
        __wbindgen_init_externref_table: function() {
            const table = wasm.__wbindgen_externrefs;
            table.set(0, undefined);
            table.set(1024, undefined);
            table.set(1025, null);
            table.set(1026, true);
            table.set(1027, false);
        },
    };
    return {
        __proto__: null,
        "./app_bg.js": import0,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js": import1,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js": import2,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js": import3,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js": import4,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js": import5,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js": import6,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js": import7,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js": import8,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js": import9,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js": import10,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js": import11,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js": import12,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js": import13,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js": import14,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import15,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js": import16,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import17,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js": import18,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js": import19,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/service_worker.js": import20,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js": import21,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js": import22,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/pipelines.js": import23,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js": import24,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js": import25,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/cpu_canvas_gl.js": import26,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/cpu_canvas_gl.js": import27,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import28,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import29,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import30,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import31,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import32,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js": import33,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import34,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import35,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import36,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import37,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js": import38,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import39,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import40,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import41,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import42,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/cpu_canvas_gl.js": import43,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js": import44,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/cpu_canvas.js": import45,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js": import46,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js": import47,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js": import48,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js": import49,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js": import50,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import51,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/health.js": import52,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import53,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/platform.js": import54,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import55,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/islands/js_bridge.js": import56,
        "./snippets/rune-bcdf3621eaa7cec8/src/platform/web/bridge.js": import57,
        "./snippets/rune-text-3b942e9dab7e9790/src/segmenter/web.js": import58,
        "./snippets/rune-text-raster-d0ea3afe13fe1fbc/src/raster/browser_platform.js": import59,
        "./snippets/rune-gpu-4303e599f0048915/src/webgpu/hot.js": import60,
        "./snippets/rune-gpu-4303e599f0048915/src/webgpu/hot.js": import61,
        "./snippets/rune-gpu-4303e599f0048915/src/webgpu/hot.js": import62,
        "./snippets/rune-image-290a1f3643548f35/src/from_url.js": import63,
    };
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke_______true__1_(arg0, arg1) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke_______true__1_(arg0, arg1);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke_______true_(arg0, arg1) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke_______true_(arg0, arg1);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___rune_gpu_ab6e7d5478b66a2b___webgpu__bindings__GpuUncapturedErrorEvent______true_(arg0, arg1, arg2) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___rune_gpu_ab6e7d5478b66a2b___webgpu__bindings__GpuUncapturedErrorEvent______true_(arg0, arg1, arg2);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true_(arg0, arg1, arg2) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true_(arg0, arg1, arg2);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__13(arg0, arg1, arg2) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__13(arg0, arg1, arg2);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__14(arg0, arg1, arg2) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__14(arg0, arg1, arg2);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__15(arg0, arg1, arg2) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__15(arg0, arg1, arg2);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__16(arg0, arg1, arg2) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__16(arg0, arg1, arg2);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__17(arg0, arg1, arg2) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__17(arg0, arg1, arg2);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__18(arg0, arg1, arg2) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array______true__18(arg0, arg1, arg2);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___wasm_bindgen_80e9ebdc3c84bff7___JsValue__core_37ee0ce0c4cd57d5___result__Result_____wasm_bindgen_80e9ebdc3c84bff7___JsError___true_(arg0, arg1, arg2) {
    const ret = wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___wasm_bindgen_80e9ebdc3c84bff7___JsValue__core_37ee0ce0c4cd57d5___result__Result_____wasm_bindgen_80e9ebdc3c84bff7___JsError___true_(arg0, arg1, arg2);
    if (ret[1]) {
        throw takeFromExternrefTable0(ret[0]);
    }
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Function_fn_wasm_bindgen_80e9ebdc3c84bff7___JsValue_____wasm_bindgen_80e9ebdc3c84bff7___sys__Undefined___js_sys_f25226a494a96351___Function_fn_wasm_bindgen_80e9ebdc3c84bff7___JsValue_____wasm_bindgen_80e9ebdc3c84bff7___sys__Undefined_______true_(arg0, arg1, arg2, arg3) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Function_fn_wasm_bindgen_80e9ebdc3c84bff7___JsValue_____wasm_bindgen_80e9ebdc3c84bff7___sys__Undefined___js_sys_f25226a494a96351___Function_fn_wasm_bindgen_80e9ebdc3c84bff7___JsValue_____wasm_bindgen_80e9ebdc3c84bff7___sys__Undefined_______true_(arg0, arg1, arg2, arg3);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array__web_sys_4e03966291612186___features__gen_ResizeObserver__ResizeObserver______true_(arg0, arg1, arg2, arg3) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___js_sys_f25226a494a96351___Array__web_sys_4e03966291612186___features__gen_ResizeObserver__ResizeObserver______true_(arg0, arg1, arg2, arg3);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___bool______true_(arg0, arg1, arg2) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___bool______true_(arg0, arg1, arg2);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___bool__wasm_bindgen_80e9ebdc3c84bff7___JsValue__true_(arg0, arg1, arg2) {
    const ret = wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___bool__wasm_bindgen_80e9ebdc3c84bff7___JsValue__true_(arg0, arg1, arg2);
    return ret;
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String______true_(arg0, arg1, arg2) {
    const ptr0 = passStringToWasm0(arg2, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String______true_(arg0, arg1, ptr0, len0);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__bool__true_(arg0, arg1, arg2) {
    const ptr0 = passStringToWasm0(arg2, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__bool__true_(arg0, arg1, ptr0, len0);
    return ret !== 0;
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__bool______true_(arg0, arg1, arg2, arg3) {
    const val2 = +arg3;
    const ptr0 = passStringToWasm0(arg2, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__bool______true_(arg0, arg1, ptr0, len0, val2);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__alloc_42d2b33bd937efdb___string__String______true_(arg0, arg1, arg2, arg3) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(arg2, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(arg3, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__alloc_42d2b33bd937efdb___string__String______true_(arg0, arg1, ptr0, len0, ptr1, len1);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___u8__u32__f32__f32______true_(arg0, arg1, arg2, arg3, arg4, arg5) {
    wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___u8__u32__f32__f32______true_(arg0, arg1, arg2, arg3, arg4, arg5);
}

function wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__f32__f32__f32__alloc_42d2b33bd937efdb___vec__Vec_u32___true_(arg0, arg1, arg2, arg3, arg4, arg5) {
    const val2 = +arg3;
    const val3 = +arg4;
    const val4 = +arg5;
    const ptr0 = passStringToWasm0(arg2, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.wasm_bindgen_80e9ebdc3c84bff7___convert__closures_____invoke___alloc_42d2b33bd937efdb___string__String__f32__f32__f32__alloc_42d2b33bd937efdb___vec__Vec_u32___true_(arg0, arg1, ptr0, len0, val2, val3, val4);
    var v5 = getArrayU32FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
    return v5;
}


const __wbindgen_enum_RequestCache = ["default", "no-store", "reload", "no-cache", "force-cache", "only-if-cached"];


const __wbindgen_enum_RequestRedirect = ["follow", "error", "manual"];


const __wbindgen_enum_ResizeObserverBoxOptions = ["border-box", "content-box", "device-pixel-content-box"];


const __wbindgen_enum_VisibilityState = ["hidden", "visible"];
const JsIslandHandleFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_jsislandhandle_free(ptr, 1));

function addToExternrefTable0(obj) {
    const idx = wasm.__externref_table_alloc();
    wasm.__wbindgen_externrefs.set(idx, obj);
    return idx;
}

const CLOSURE_DTORS = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(state => wasm.__wbindgen_destroy_closure(state.a, state.b));

function debugString(val) {
    switch (typeof val) {
        // primitive types
        case 'number':
        case 'boolean':
        case 'undefined':
        return `${val}`;
        case 'string':
        return JSON.stringify(val);
        case 'bigint':
        return `${val}n`;
        case 'symbol':
        return val.description !== undefined
            ? `Symbol(${val.description})`
            : 'Symbol';
        case 'function':
        return typeof val.name === 'string' && val.name !== ''
            ? `Function(${val.name})`
            : 'Function';
        case 'object': {
            if (val === null) {
                return 'null';
            }
            // objects
            if (Array.isArray(val)) {
                return '[' + Array.from(val, debugString).join(', ') + ']';
            }
            // errors
            if (val instanceof Error) {
                return `${val.name}: ${val.message}\n${val.stack}`;
            }

            const toStringOutput = toString.call(val);
            // Test for built-in
            const className = /\[object ([^\]]+)\]/.exec(toStringOutput)?.[1];

            // Failed to match the standard '[object ClassName]'
            if (className === undefined) {
                return toStringOutput;
            }
            if (className === 'Object') {
                // we're a user defined class or Object
                // JSON.stringify avoids problems with cycles, and is generally much
                // easier than looping through ownProperties of `val`.
                try {
                    return 'Object(' + JSON.stringify(val) + ')';
                } catch (_) {
                    return 'Object';
                }
            }
            // TODO we could test for more things here, like `Set`s and `Map`s.
            return className;
        }
        // Per MDN: 'This list of values is exhaustive.'
        // https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/typeof#description
    }
}

function getArrayF32FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getFloat32ArrayMemory0().subarray(ptr / 4, ptr / 4 + len);
}

function getArrayF64FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getFloat64ArrayMemory0().subarray(ptr / 8, ptr / 8 + len);
}

function getArrayU32FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getUint32ArrayMemory0().subarray(ptr / 4, ptr / 4 + len);
}

function getArrayU8FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getUint8ArrayMemory0().subarray(ptr / 1, ptr / 1 + len);
}

let cachedDataViewMemory0 = null;
function getDataViewMemory0() {
    if (cachedDataViewMemory0 === null || cachedDataViewMemory0.buffer.detached === true || (cachedDataViewMemory0.buffer.detached === undefined && cachedDataViewMemory0.buffer !== wasm.memory.buffer)) {
        cachedDataViewMemory0 = new DataView(wasm.memory.buffer);
    }
    return cachedDataViewMemory0;
}

let cachedFloat32ArrayMemory0 = null;
function getFloat32ArrayMemory0() {
    if (cachedFloat32ArrayMemory0 === null || cachedFloat32ArrayMemory0.byteLength === 0) {
        cachedFloat32ArrayMemory0 = new Float32Array(wasm.memory.buffer);
    }
    return cachedFloat32ArrayMemory0;
}

let cachedFloat64ArrayMemory0 = null;
function getFloat64ArrayMemory0() {
    if (cachedFloat64ArrayMemory0 === null || cachedFloat64ArrayMemory0.byteLength === 0) {
        cachedFloat64ArrayMemory0 = new Float64Array(wasm.memory.buffer);
    }
    return cachedFloat64ArrayMemory0;
}

function getStringFromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return decodeText(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}

let cachedUint32ArrayMemory0 = null;
function getUint32ArrayMemory0() {
    if (cachedUint32ArrayMemory0 === null || cachedUint32ArrayMemory0.byteLength === 0) {
        cachedUint32ArrayMemory0 = new Uint32Array(wasm.memory.buffer);
    }
    return cachedUint32ArrayMemory0;
}

let cachedUint8ArrayMemory0 = null;
function getUint8ArrayMemory0() {
    if (cachedUint8ArrayMemory0 === null || cachedUint8ArrayMemory0.byteLength === 0) {
        cachedUint8ArrayMemory0 = new Uint8Array(wasm.memory.buffer);
    }
    return cachedUint8ArrayMemory0;
}

function handleError(f, args) {
    try {
        return f.apply(this, args);
    } catch (e) {
        const idx = addToExternrefTable0(e);
        wasm.__wbindgen_exn_store(idx);
    }
}

function isLikeNone(x) {
    return x === undefined || x === null;
}

function makeClosure(arg0, arg1, f) {
    const state = { a: arg0, b: arg1, cnt: 1 };
    const real = (...args) => {

        // First up with a closure we increment the internal reference
        // count. This ensures that the Rust closure environment won't
        // be deallocated while we're invoking it.
        state.cnt++;
        try {
            return f(state.a, state.b, ...args);
        } finally {
            real._wbg_cb_unref();
        }
    };
    real._wbg_cb_unref = () => {
        if (--state.cnt === 0) {
            wasm.__wbindgen_destroy_closure(state.a, state.b);
            state.a = 0;
            CLOSURE_DTORS.unregister(state);
        }
    };
    CLOSURE_DTORS.register(real, state, state);
    return real;
}

function makeMutClosure(arg0, arg1, f) {
    const state = { a: arg0, b: arg1, cnt: 1 };
    const real = (...args) => {

        // First up with a closure we increment the internal reference
        // count. This ensures that the Rust closure environment won't
        // be deallocated while we're invoking it.
        state.cnt++;
        const a = state.a;
        state.a = 0;
        try {
            return f(a, state.b, ...args);
        } finally {
            state.a = a;
            real._wbg_cb_unref();
        }
    };
    real._wbg_cb_unref = () => {
        if (--state.cnt === 0) {
            wasm.__wbindgen_destroy_closure(state.a, state.b);
            state.a = 0;
            CLOSURE_DTORS.unregister(state);
        }
    };
    CLOSURE_DTORS.register(real, state, state);
    return real;
}

function passArray32ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 4, 4) >>> 0;
    getUint32ArrayMemory0().set(arg, ptr / 4);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArray8ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 1, 1) >>> 0;
    getUint8ArrayMemory0().set(arg, ptr / 1);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArrayF64ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 8, 8) >>> 0;
    getFloat64ArrayMemory0().set(arg, ptr / 8);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passStringToWasm0(arg, malloc, realloc) {
    if (realloc === undefined) {
        const buf = cachedTextEncoder.encode(arg);
        const ptr = malloc(buf.length, 1) >>> 0;
        getUint8ArrayMemory0().subarray(ptr, ptr + buf.length).set(buf);
        WASM_VECTOR_LEN = buf.length;
        return ptr;
    }

    let len = arg.length;
    let ptr = malloc(len, 1) >>> 0;

    const mem = getUint8ArrayMemory0();

    let offset = 0;

    for (; offset < len; offset++) {
        const code = arg.charCodeAt(offset);
        if (code > 0x7F) break;
        mem[ptr + offset] = code;
    }
    if (offset !== len) {
        if (offset !== 0) {
            arg = arg.slice(offset);
        }
        ptr = realloc(ptr, len, len = offset + arg.length * 3, 1) >>> 0;
        const view = getUint8ArrayMemory0().subarray(ptr + offset, ptr + len);
        const ret = cachedTextEncoder.encodeInto(arg, view);

        offset += ret.written;
        ptr = realloc(ptr, len, offset, 1) >>> 0;
    }

    WASM_VECTOR_LEN = offset;
    return ptr;
}

function takeFromExternrefTable0(idx) {
    const value = wasm.__wbindgen_externrefs.get(idx);
    wasm.__externref_table_dealloc(idx);
    return value;
}

let cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true });
cachedTextDecoder.decode();
const MAX_SAFARI_DECODE_BYTES = 2146435072;
let numBytesDecoded = 0;
function decodeText(bytes) {
    numBytesDecoded += bytes.length;
    if (numBytesDecoded >= MAX_SAFARI_DECODE_BYTES) {
        cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true });
        cachedTextDecoder.decode();
        numBytesDecoded = bytes.length;
    }
    return cachedTextDecoder.decode(bytes);
}

const cachedTextEncoder = new TextEncoder();

if (!('encodeInto' in cachedTextEncoder)) {
    cachedTextEncoder.encodeInto = function (arg, view) {
        const buf = cachedTextEncoder.encode(arg);
        view.set(buf);
        return {
            read: arg.length,
            written: buf.length
        };
    };
}

let WASM_VECTOR_LEN = 0;

let wasmModule, wasmInstance, wasm;
function __wbg_finalize_init(instance, module) {
    wasmInstance = instance;
    wasm = instance.exports;
    wasmModule = module;
    cachedDataViewMemory0 = null;
    cachedFloat32ArrayMemory0 = null;
    cachedFloat64ArrayMemory0 = null;
    cachedUint32ArrayMemory0 = null;
    cachedUint8ArrayMemory0 = null;
    wasm.__wbindgen_start();
    return wasm;
}

async function __wbg_load(module, imports) {
    if (typeof Response === 'function' && module instanceof Response) {
        if (!module.ok) {
            throw new Error(`failed to fetch Wasm: ${module.status} ${module.statusText} fetching '${module.url}'`);
        }

        if (typeof WebAssembly.instantiateStreaming === 'function') {
            try {
                return await WebAssembly.instantiateStreaming(module, imports);
            } catch (e) {
                const validResponse = expectedResponseType(module.type);

                if (validResponse && module.headers.get('Content-Type') !== 'application/wasm') {
                    console.warn("`WebAssembly.instantiateStreaming` failed because your server does not serve Wasm with `application/wasm` MIME type. Falling back to `WebAssembly.instantiate` which is slower. Original error:\n", e);

                } else { throw e; }
            }
        }

        const bytes = await module.arrayBuffer();
        return await WebAssembly.instantiate(bytes, imports);
    } else {
        const instance = await WebAssembly.instantiate(module, imports);

        if (instance instanceof WebAssembly.Instance) {
            return { instance, module };
        } else {
            return instance;
        }
    }

    function expectedResponseType(type) {
        switch (type) {
            case 'basic': case 'cors': case 'default': return true;
        }
        return false;
    }
}

function initSync(module) {
    if (wasm !== undefined) return wasm;


    if (module !== undefined) {
        if (Object.getPrototypeOf(module) === Object.prototype) {
            ({module} = module)
        } else {
            console.warn('using deprecated parameters for `initSync()`; pass a single object instead')
        }
    }

    const imports = __wbg_get_imports();
    if (!(module instanceof WebAssembly.Module)) {
        module = new WebAssembly.Module(module);
    }
    const instance = new WebAssembly.Instance(module, imports);
    return __wbg_finalize_init(instance, module);
}

let __wbg_init_promise;
async function __wbg_init(module_or_path) {
    if (wasm !== undefined) return wasm;
    if (__wbg_init_promise === undefined) {
        __wbg_init_promise = __wbg_init_once(module_or_path);
        __wbg_init_promise.catch(() => { __wbg_init_promise = undefined; });
    }
    return __wbg_init_promise;
}

async function __wbg_init_once(module_or_path) {

    if (module_or_path !== undefined) {
        if (Object.getPrototypeOf(module_or_path) === Object.prototype) {
            ({module_or_path} = module_or_path)
        } else {
            console.warn('using deprecated parameters for the initialization function; pass a single object instead')
        }
    }

    if (module_or_path === undefined) {
        module_or_path = new URL('app_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
