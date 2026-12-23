"""Discount codes: percent off the whole cart."""
CODES = {"SAVE10": 10, "SAVE25": 25}


class Discounts:
    def __init__(self):
        self.used = []

    def apply(self, total_cents: int, code: str) -> int:
        if code not in CODES:
            raise ValueError(f"unknown code {code!r}")
        if code in self.used:
            raise ValueError(f"code {code!r} already used")
        self.used.append(code)
        return total_cents - total_cents * CODES[code] // 100

    def available(self) -> list:
        return sorted(c for c in CODES if c not in self.used)
