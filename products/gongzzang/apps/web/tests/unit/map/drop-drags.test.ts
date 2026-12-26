import { expect, it, vi } from "vitest";
import { dropDrags } from "@/lib/map/listing-map-runtime";

it("hands on a press, and not the click at the end of a drag", () => {
  const map = document.createElement("div");
  const ground = map.appendChild(document.createElement("canvas"));
  const pressed = vi.fn();
  ground.addEventListener("click", pressed);
  const stop = dropDrags(map);
  const press = (x: number, detail = 1) => {
    ground.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientX: 100 }));
    ground.dispatchEvent(new MouseEvent("click", { bubbles: true, clientX: x, detail }));
  };
  press(103);
  expect(pressed).toHaveBeenCalledTimes(1);
  press(160);
  expect(pressed).toHaveBeenCalledTimes(1);
  // From the keyboard.
  press(0, 0);
  expect(pressed).toHaveBeenCalledTimes(2);
  stop();
  press(160);
  expect(pressed).toHaveBeenCalledTimes(3);
});
