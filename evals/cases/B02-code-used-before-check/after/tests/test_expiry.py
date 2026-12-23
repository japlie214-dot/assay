import datetime

import pytest

from cartlib.discount import Discounts


def test_expired_code_refused():
    with pytest.raises(ValueError):
        Discounts().apply(1000, "SAVE25", today=datetime.date(2026, 2, 1))
