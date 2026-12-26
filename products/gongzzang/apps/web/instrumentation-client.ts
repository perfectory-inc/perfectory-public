import { reportUncaught } from "@/lib/faults";

window.addEventListener("error", ({ error }) => reportUncaught(error));
window.addEventListener("unhandledrejection", ({ reason }) => reportUncaught(reason));
