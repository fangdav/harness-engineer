def find(order_id: int):
    return {"id": order_id, "total_cents": 0}


def refund(order_id: int):
    return {"id": order_id, "refunded": True}
