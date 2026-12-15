// The window and PDF.js workers each have their own built-ins.
if (typeof Promise.withResolvers !== 'function') {
  Object.defineProperty(Promise, 'withResolvers', {
    configurable: true, writable: true,
    value(this: PromiseConstructor) {
      let resolve!: (value: unknown) => void, reject!: (reason?: unknown) => void;
      const promise = new this((done, fail) => { resolve = done; reject = fail; });
      return { promise, resolve, reject };
    },
  });
}

// PDF.js trims compiled font buffers before sending them to the viewer.
if (typeof Reflect.get(ArrayBuffer.prototype, 'transferToFixedLength') !== 'function') {
  Object.defineProperty(ArrayBuffer.prototype, 'transferToFixedLength', {
    configurable: true, writable: true,
    value(this: ArrayBuffer, byteLength = this.byteLength) {
      const result = new Uint8Array(byteLength);
      result.set(new Uint8Array(this, 0, Math.min(this.byteLength, result.length)));
      structuredClone(this, { transfer: [this] });
      return result.buffer;
    },
  });
}

// PDF.js iterates text streams. macOS 15's WKWebView has ReadableStream,
// but lacks its async iterator even when other recent JavaScript APIs exist.
export async function* streamValues<T>(this: ReadableStream<T>, options: { preventCancel?: boolean } = {}) {
  const reader = this.getReader();
  let finished = false;
  try {
    while (true) {
      const result = await reader.read();
      if (result.done) { finished = true; return; }
      yield result.value;
    }
  } finally {
    try { if (!finished && !options.preventCancel) await reader.cancel(); }
    finally { reader.releaseLock(); }
  }
}
if (!(Symbol.asyncIterator in ReadableStream.prototype)) {
  Object.defineProperty(ReadableStream.prototype, Symbol.asyncIterator, { configurable: true, writable: true, value: streamValues });
}
