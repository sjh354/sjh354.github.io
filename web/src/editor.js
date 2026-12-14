import { Crepe } from "@milkdown/crepe";
import "@milkdown/crepe/theme/common/style.css";
import "@milkdown/crepe/theme/frame.css";

const textarea = document.getElementById("body");
const root = document.getElementById("editor");

async function upload(file) {
  const form = new FormData();
  form.append("file", file);
  const res = await fetch("/admin/upload", { method: "POST", body: form });
  if (!res.ok) {
    alert(`업로드 실패: ${await res.text()}`);
    throw new Error(res.statusText);
  }
  return (await res.json()).url;
}

const crepe = new Crepe({
  root,
  defaultValue: textarea.value,
  features: { [Crepe.Feature.TopBar]: true },
  featureConfigs: {
    [Crepe.Feature.ImageBlock]: { onUpload: upload },
  },
});
await crepe.create();
textarea.hidden = true;

let dirty = false;
crepe.on((listener) => listener.markdownUpdated(() => (dirty = true)));
textarea.form.addEventListener("input", () => (dirty = true));
textarea.form.addEventListener("submit", () => {
  textarea.value = crepe.getMarkdown();
  dirty = false;
});
addEventListener("beforeunload", (e) => {
  if (dirty) e.preventDefault();
});
