"""Cart: lines of (item, qty, unit price in cents). Totals round once per line."""


class Cart:
    def __init__(self):
        self.lines = {}  # item -> [qty, unit_cents]

    def add(self, item: str, qty: int, unit_cents: int) -> None:
        if qty <= 0:
            raise ValueError("qty must be positive")
        if unit_cents < 0:
            raise ValueError("price must not be negative")
        line = self.lines.setdefault(item, [0, unit_cents])
        line[0] += qty
        line[1] = unit_cents

    def remove(self, item: str) -> None:
        del self.lines[item]

    def item_count(self) -> int:
        return sum(q for q, _ in self.lines.values())

    def total(self) -> int:
        return sum(q * p for q, p in self.lines.values())

    def merge(self, other: "Cart") -> None:
        for item, (qty, unit_cents) in other.lines.items():
            self.lines[item] = [qty, unit_cents]
