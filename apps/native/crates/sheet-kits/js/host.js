/// Pages kits reach for while they draw. Nothing here does anything.
globalThis.process ??= { env: {} };
for (const k of ['setTimeout', 'setInterval', 'requestAnimationFrame', 'queueMicrotask', 'clearTimeout', 'clearInterval', 'cancelAnimationFrame']) globalThis[k] ??= () => 0;
globalThis.console ??= { log() {}, warn() {}, error() {}, info() {} };
const plain = class { constructor(_, o) { this.o = o ?? {}; } format(v) { return v instanceof Date ? v.toISOString().slice(0, 10) : Number(v).toFixed(this.o.maximumFractionDigits ?? this.o.minimumFractionDigits ?? 0).replace(/\B(?=(\d{3})+(?!\d))/g, ','); } formatToParts(v) { return [{ type: 'integer', value: this.format(v) }]; } resolvedOptions() { return { locale: 'en', timeZone: 'UTC' }; } };
globalThis.Intl ??= { NumberFormat: plain, DateTimeFormat: plain, RelativeTimeFormat: plain, PluralRules: class { select() { return 'other'; } }, Collator: class { compare(a, b) { return a < b ? -1 : a > b ? 1 : 0; } } };
