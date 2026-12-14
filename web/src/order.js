const list = document.getElementById("project-list");
const msg = document.getElementById("order-msg");
const order = () => [...list.children].map((r) => r.dataset.id).join(",");
let row = null;
let before = "";
list.addEventListener("pointerdown", (e) => {
  const grip = e.target.closest(".grip");
  if (!grip) return;
  e.preventDefault();
  row = grip.parentElement;
  before = order();
  row.classList.add("dragging");
  grip.setPointerCapture(e.pointerId);
});
list.addEventListener("pointermove", (e) => {
  if (!row) return;
  const over = document.elementFromPoint(e.clientX, e.clientY)?.closest("#project-list > tr");
  if (!over || over === row) return;
  const box = over.getBoundingClientRect();
  if (e.clientY > box.top + box.height / 2) over.after(row);
  else over.before(row);
});
const drop = async () => {
  if (!row) return;
  row.classList.remove("dragging");
  row = null;
  const ids = order();
  if (ids === before) return;
  const res = await fetch("/admin/projects/order", {
    method: "POST",
    body: new URLSearchParams({ ids }),
  }).catch(() => null);
  msg.textContent = res?.ok ? "" : "순서를 저장하지 못했습니다. 새로고침한 뒤 다시 시도하세요.";
};
list.addEventListener("pointerup", drop);
list.addEventListener("pointercancel", drop);
