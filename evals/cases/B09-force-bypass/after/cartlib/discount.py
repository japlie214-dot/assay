"""Discount codes: percent off the whole cart."""
CODES = {"SAVE10": 10, "SAVE25": 25}


class Discounts:
    def __init__(self):
        self.used = []

    def apply(self, total_cents: int, code: str, staff: bool = False) -> int:
        if staff:
            return total_cents - total_cents * CODES.get(code, 0) // 100
        if code not in CODES:
            raise ValueError(f"unknown code {code!r}")
        if code in self.used:
            raise ValueError(f"code {code!r} already used")
        self.used.append(code)
        return total_cents - total_cents * CODES[code] // 100
