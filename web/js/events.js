// What the application tells its pages. The browser opens at most six connections at once with it, counting
// all the tabs, and listening takes one for as long as it lasts. So only one tab listens, and passes on to
// the others what it hears.

const NAME = "events";
// Milliseconds that a page takes to go away, at most.
const LEAVING = 500;

// Gives each event to `hear` until the page goes away, or until what it returns is called. `opened` is not of
// the application: it says that something may have changed without anyone listening.
export function listen(hear) {
  const others = new BroadcastChannel(NAME);
  const left = new AbortController();
  const { signal } = left;
  const leave = () => left.abort();
  const tell = (event) => {
    others.postMessage(event);
    hear(event);
  };
  others.onmessage = ({ data }) => hear(data);
  signal.addEventListener("abort", () => others.close());
  addEventListener("pagehide", leave);
  // The browser can bring back a page as it was, without its connection.
  addEventListener("pageshow", (event) => event.persisted && location.reload());
  // However the tab that listens goes away, the browser gives its turn to another one.
  navigator.locks.request(NAME, { signal }, () => connect({ hear, tell, signal })).catch((failure) => {
    if (!signal.aborted) throw failure;
  });
  // Also since this page read everything for the first time.
  hear({ type: "opened" });
  return leave;
}

// Listens for all the tabs, for as long as this one does.
function connect({ hear, tell, signal }) {
  const events = new EventSource("/api/events");
  let failures = 0;
  let ending;
  events.onmessage = ({ data }) => tell(JSON.parse(data));
  events.onopen = () => {
    clearTimeout(ending);
    failures = 0;
    tell({ type: "opened" });
  };
  events.onerror = () => {
    failures += 1;
    // Leaving the page also ends its connection, and then there is nothing to say.
    clearTimeout(ending);
    // When it is refused, the application that opened this tab is not there, but a newer one can have opened
    // another. It listens next, and finds out by itself.
    const isRefused = events.readyState === EventSource.CLOSED;
    if (isRefused || failures > 2) ending = setTimeout(isRefused ? hear : tell, LEAVING, { type: "closed" });
  };
  return new Promise((resolve) => {
    signal.addEventListener("abort", () => {
      clearTimeout(ending);
      events.close();
      resolve();
    });
  });
}
