const LOADED = "__naverMapsLoaded";
/** How long the map program may take before the visitor is told: past this a slow line is as good as none. */
const LOAD_TIMEOUT_MS = 20_000;

let loading: Promise<typeof naver> | null = null;

/**
 * Loads the Naver Maps program once, on the page that shows a map, and gives its `naver`. A load that fails is
 * forgotten, so the next call tries again.
 *
 * The program calls `callback` when it and its submodules are in; the script's own `load` event comes before `gl` is,
 * and a map made then is not a GL map. `callback` never comes when a submodule does not exist.
 */
export function loadNaverMaps(clientId: string): Promise<typeof naver> {
  loading ??= new Promise<typeof naver>((resolve, reject) => {
    const script = document.createElement("script");
    const timer = setTimeout(() => fail("timed out"), LOAD_TIMEOUT_MS);
    const fail = (why: string) => {
      clearTimeout(timer);
      script.remove();
      loading = null;
      // As `fetch` says that nothing answered: the visitor is told to look at their connection.
      reject(new TypeError(`the Naver Maps program ${why}`));
    };
    Object.assign(window, {
      [LOADED]: () => {
        clearTimeout(timer);
        resolve(naver);
      },
    });
    script.src = `https://oapi.map.naver.com/openapi/v3/maps.js?${new URLSearchParams({
      ncpKeyId: clientId,
      submodules: "gl",
      callback: LOADED,
    })}`;
    script.onerror = () => fail("could not be fetched");
    document.head.append(script);
  });
  return loading;
}
