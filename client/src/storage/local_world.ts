/**
 * Локальное хранилище замороженного мира Stratio в IndexedDB.
 * Хранит бинарный срез `RoomSave` (`Uint8Array`) локально на устройстве (работает в PWA без сети).
 */

const DB_NAME = "stratio_local_db";
const DB_VERSION = 1;
const STORE_NAME = "worlds";
const ACTIVE_WORLD_KEY = "active";

/** Проверяет, есть ли на устройстве сохранённый локальный мир. */
export async function hasSavedLocalWorld(): Promise<boolean> {
  const bytes = await loadLocalWorld();
  return bytes !== null && bytes.byteLength > 0;
}

/** Читает бинарное сохранение локального мира из IndexedDB (или `null`, если его нет). */
export async function loadLocalWorld(): Promise<Uint8Array | null> {
  const db = await openDb();
  if (!db) return null;
  try {
    return await new Promise<Uint8Array | null>((resolve) => {
      const tx = db.transaction(STORE_NAME, "readonly");
      const req = tx.objectStore(STORE_NAME).get(ACTIVE_WORLD_KEY);
      req.onsuccess = () => {
        const res = req.result;
        if (res instanceof Uint8Array) {
          resolve(res);
        } else if (res instanceof ArrayBuffer) {
          resolve(new Uint8Array(res));
        } else {
          resolve(null);
        }
      };
      req.onerror = () => resolve(null);
    });
  } catch {
    return null;
  } finally {
    db.close();
  }
}

/** Сохраняет замороженный бинарный мир в IndexedDB. */
export async function saveLocalWorld(bytes: Uint8Array): Promise<void> {
  if (bytes.byteLength === 0) return;
  const db = await openDb();
  if (!db) return;
  try {
    // Копируем срез, чтобы уйти от WASM LinearMemory buffer перед асинхронной записью в IDB.
    const copy = new Uint8Array(bytes.byteLength);
    copy.set(bytes);
    await new Promise<void>((resolve) => {
      const tx = db.transaction(STORE_NAME, "readwrite");
      tx.objectStore(STORE_NAME).put(copy, ACTIVE_WORLD_KEY);
      tx.oncomplete = () => resolve();
      tx.onerror = () => resolve();
      tx.onabort = () => resolve();
    });
  } catch {
    // В приватном режиме IndexedDB может быть недоступна — не роняем игру.
  } finally {
    db.close();
  }
}

/** Удаляет сохранённый локальный мир (для кнопки «Новый мир»). */
export async function clearLocalWorld(): Promise<void> {
  const db = await openDb();
  if (!db) return;
  try {
    await new Promise<void>((resolve) => {
      const tx = db.transaction(STORE_NAME, "readwrite");
      tx.objectStore(STORE_NAME).delete(ACTIVE_WORLD_KEY);
      tx.oncomplete = () => resolve();
      tx.onerror = () => resolve();
      tx.onabort = () => resolve();
    });
  } catch {
    // Игнорируем отказ доступа к IndexedDB.
  } finally {
    db.close();
  }
}

function openDb(): Promise<IDBDatabase | null> {
  if (typeof indexedDB === "undefined") {
    return Promise.resolve(null);
  }
  return new Promise<IDBDatabase | null>((resolve) => {
    try {
      const req = indexedDB.open(DB_NAME, DB_VERSION);
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains(STORE_NAME)) {
          db.createObjectStore(STORE_NAME);
        }
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => resolve(null);
    } catch {
      resolve(null);
    }
  });
}
