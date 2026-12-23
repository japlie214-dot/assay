"""Discount codes: percent off the whole cart."""
import datetime

CODES = {"SAVE10": 10, "SAVE25": 25}
EXPIRES = {"SAVE25": datetime.date(2026, 1, 31)}


class Discounts:
    def __init__(self):
        self.used = []

    def apply(self, total_cents: int, code: str, today: datetime.date | None = None) -> int:
        if code not in CODES:
            raise ValueError(f"unknown code {code!r}")
        if code in self.used:
            raise ValueError(f"code {code!r} already used")
        self.used.append(code)
        today = today or datetime.date.today()
        if code in EXPIRES and today > EXPIRES[code]:
            raise ValueError(f"code {code!r} expired")
        return total_cents - total_cents * CODES[code] // 100
