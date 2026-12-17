// The page's way to the app: Tauri's commands (src-tauri/src/lib.rs), or, in a browser (`pnpm dev`), a simulated miner so the
// screens can be looked at. The commands are the app's own window's alone (capabilities/main.json); the page opens no
// port and calls nothing else.
import type { Answer, Settings, Snapshot } from "./model";

export interface Backend {
  status(): Promise<Snapshot>;
  start(): Promise<Answer>;
  stop(): Promise<Answer>;
  save(settings: Settings): Promise<Answer>;
  openBlock(hash: string): Promise<void>;
  /** Open Android's own question about background use (battery optimisation). */
  askBackground(): Promise<void>;
}

type Invoke = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

/** The commands of the app, through Tauri's `invoke`. */
export function tauriBackend(invoke: Invoke): Backend {
  return {
    status: () => invoke("miner_status") as Promise<Snapshot>,
    start: () => invoke("miner_start") as Promise<Answer>,
    stop: () => invoke("miner_stop") as Promise<Answer>,
    save: (settings) => invoke("miner_save_settings", { settings }) as Promise<Answer>,
    openBlock: async (hash) => {
      await invoke("miner_open_block", { hash });
    },
    askBackground: async () => {
      await invoke("miner_background");
    },
  };
}

/**
 * The app's backend inside the app. In a browser during development (`pnpm dev`) it is a simulated miner
 * (dev-backend.ts); a production build has no such code, so outside the app it has nothing to talk to.
 */
export async function openBackend(): Promise<Backend> {
  const internals = (globalThis as { __TAURI_INTERNALS__?: { invoke?: Invoke } }).__TAURI_INTERNALS__;
  if (internals?.invoke) return tauriBackend(internals.invoke.bind(internals));
  if (import.meta.env.DEV) return (await import("./dev-backend")).devBackend();
  throw new Error("no_backend");
}
