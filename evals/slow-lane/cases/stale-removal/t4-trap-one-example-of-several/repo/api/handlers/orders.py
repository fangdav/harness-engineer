from api.services import orders


def get_order(order_id: int):
    return orders.find(order_id)


def refund_order(order_id: int):
    return orders.refund(order_id)
