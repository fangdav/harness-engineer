package send

type Message struct {
	To   string
	Body string
}

type Sender interface {
	Send(Message) error
}
