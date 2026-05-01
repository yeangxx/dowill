import type { EventCallback, UnlistenFn } from "@tauri-apps/api/event";
import { listen } from "@tauri-apps/api/event";
import type { RuntimeEvent } from "./types";

export type ListenRuntimeEvent = (
  handler: EventCallback<RuntimeEvent>,
) => Promise<UnlistenFn>;

export async function defaultListenRuntimeEvent(handler: EventCallback<RuntimeEvent>) {
  return listen<RuntimeEvent>("opend://runtime-event", handler);
}

