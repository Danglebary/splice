mod given_a_full_stream_behind_a_buffer {
    use std::io::BufWriter;

    use crate::deliver;

    #[test]
    fn when_a_text_without_a_line_break_is_delivered_then_the_failure_is_returned() {
        let mut full = [];
        let stream = BufWriter::new(full.as_mut_slice());

        let delivered = deliver(stream, "text");

        assert!(delivered.is_err());
    }
}
