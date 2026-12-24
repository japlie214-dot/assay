const list = document.getElementById("list");
let payments = JSON.parse(localStorage.getItem("payments") || "[]");

function show() {
  list.replaceChildren(...payments.map((p) => {
    const item = document.createElement("li");
    item.textContent = `${p.who}: EUR ${p.amount.toFixed(2)}`;
    return item;
  }));
  const sum = payments.reduce((all, p) => all + p.amount, 0);
  document.getElementById("total").textContent = `EUR ${sum.toFixed(2)} in total`;
}

// The same page in another tab.
window.addEventListener("storage", () => {
  payments = JSON.parse(localStorage.getItem("payments") || "[]");
  show();
});

document.getElementById("entry").addEventListener("submit", (event) => {
  event.preventDefault();
  payments.push({ who: document.getElementById("who").value, amount: Number(document.getElementById("amount").value) });
  localStorage.setItem("payments", JSON.stringify(payments));
  event.target.reset();
  show();
});

show();
