/**
 * A minimal W3C WebDriver client for driving the installed Hearth Suite app
 * through tauri-driver (P12.3, AC-WIN-5). It speaks the protocol directly over
 * Node's built-in fetch, so the offline lockfile gains no dependency.
 *
 * tauri-driver fronts the platform driver: msedgedriver on Windows (WebView2),
 * WebKitWebDriver on Linux (WebKitGTK). The same journeys run on both, which
 * lets them be developed on Linux and proven on Windows.
 */

/** The W3C key for an element reference in WebDriver responses. */
const ELEMENT_KEY = "element-6066-11e4-a52e-4f735466cecf";

/** Wait for `probe` to return a truthy value, polling until `timeoutMs`. */
export async function until(
  probe,
  { timeoutMs = 10_000, intervalMs = 200, what = "condition" } = {},
) {
  const deadline = Date.now() + timeoutMs;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const value = await probe();
      if (value) {
        return value;
      }
    } catch (error) {
      lastError = error;
    }
    await new Promise((resolve) => setTimeout(resolve, intervalMs));
  }
  const reason = lastError ? `: ${lastError.message}` : "";
  throw new Error(`timed out after ${timeoutMs} ms waiting for ${what}${reason}`);
}

/** An XPath literal for arbitrary text (handles both quote kinds). */
export function xpathLiteral(text) {
  if (!text.includes("'")) {
    return `'${text}'`;
  }
  if (!text.includes('"')) {
    return `"${text}"`;
  }
  return `concat('${text.split("'").join(`', "'", '`)}')`;
}

/** A WebDriver session against one launched app. */
export class Session {
  constructor(baseUrl, id) {
    this.baseUrl = baseUrl;
    this.id = id;
  }

  /**
   * Launch the app at `application` and open a session.
   * @param {{ driverUrl?: string, application: string, args?: string[] }} options
   */
  static async start({ driverUrl = "http://127.0.0.1:4444", application, args = [] }) {
    const value = await request(driverUrl, "POST", "/session", {
      capabilities: {
        alwaysMatch: {
          browserName: "wry",
          "tauri:options": { application, args },
        },
      },
    });
    return new Session(driverUrl, value.sessionId);
  }

  /** Close the session, which closes the app. Never throws. */
  async end() {
    try {
      await this.call("DELETE", "");
    } catch {
      // The app may already be gone; nothing to clean up.
    }
  }

  call(method, path, body) {
    return request(this.baseUrl, method, `/session/${this.id}${path}`, body);
  }

  /** Find one element by CSS selector or XPath (prefix "xpath:"). Waits for it. */
  async find(selector, options = {}) {
    const [using, value] = selector.startsWith("xpath:")
      ? ["xpath", selector.slice("xpath:".length)]
      : ["css selector", selector];
    const found = await until(
      async () => {
        const result = await this.call("POST", "/elements", { using, value });
        return result.length > 0 ? result[0][ELEMENT_KEY] : null;
      },
      { what: selector, ...options },
    );
    return new Element(this, found);
  }

  /** Count elements matching a CSS selector, without waiting. */
  async count(selector) {
    const result = await this.call("POST", "/elements", { using: "css selector", value: selector });
    return result.length;
  }

  /** Find a button by its visible text and click it. */
  async clickButton(text, options) {
    const button = await this.find(
      `xpath://button[normalize-space(.)=${xpathLiteral(text)} and not(@disabled)]`,
      options,
    );
    await button.click();
  }

  /** Run synchronous script in the page and return its result. */
  execute(script, args = []) {
    return this.call("POST", "/execute/sync", { script, args });
  }

  /** Run script that calls the last argument (a callback) with its result. */
  executeAsync(script, args = []) {
    return this.call("POST", "/execute/async", { script, args });
  }

  /**
   * Call the embedded Rust core through the app's own IPC bridge, the same
   * path the UI uses (`hearth_invoke`). Returns the unwrapped `ok` value.
   */
  async core(method, params = {}) {
    const raw = await this.executeAsync(
      `const done = arguments[arguments.length - 1];
       window.__TAURI_INTERNALS__
         .invoke("hearth_invoke", { request: JSON.stringify({ method: arguments[0], params: arguments[1] }) })
         .then((r) => done({ raw: r }), (e) => done({ error: String(e) }));`,
      [method, params],
    );
    if (raw.error) {
      throw new Error(`core ${method}: ${raw.error}`);
    }
    const envelope = JSON.parse(raw.raw);
    if ("error" in envelope) {
      throw new Error(`core ${method}: ${envelope.error}`);
    }
    return envelope.ok;
  }

  /** A PNG screenshot of the window, as a Buffer. */
  async screenshot() {
    const base64 = await this.call("GET", "/screenshot");
    return Buffer.from(base64, "base64");
  }
}

/** One element in a session. */
export class Element {
  constructor(session, id) {
    this.session = session;
    this.id = id;
  }

  call(method, path, body) {
    return this.session.call(method, `/element/${this.id}${path}`, body);
  }

  /** The W3C reference, for passing this element as a script argument. */
  ref() {
    return { [ELEMENT_KEY]: this.id };
  }

  click() {
    return this.call("POST", "/click", {});
  }

  /** Type text into the element. */
  type(text) {
    return this.call("POST", "/value", { text });
  }

  text() {
    return this.call("GET", "/text");
  }

  property(name) {
    return this.call("GET", `/property/${name}`);
  }
}

async function request(baseUrl, method, path, body) {
  const response = await fetch(`${baseUrl}${path}`, {
    method,
    headers: { "content-type": "application/json; charset=utf-8" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  let payload;
  try {
    payload = text ? JSON.parse(text) : {};
  } catch {
    throw new Error(
      `WebDriver ${method} ${path}: HTTP ${response.status}, not JSON: ${text.slice(0, 200)}`,
    );
  }
  if (!response.ok || (payload.value && payload.value.error)) {
    const error = payload.value?.error ?? "";
    const message = payload.value?.message ?? "";
    const detail = [error, message].filter(Boolean).join(": ") || text.slice(0, 200);
    throw new Error(`WebDriver ${method} ${path}: HTTP ${response.status}: ${detail}`);
  }
  return payload.value;
}
