import katex from "katex";
import "katex/dist/katex.min.css";

for (const el of document.querySelectorAll("[data-math-style]")) {
  katex.render(el.textContent, el, {
    displayMode: el.dataset.mathStyle === "display",
    throwOnError: false,
  });
}
