"""Identity-only differences must not mask other Prometheus regressions."""

from io import BytesIO
import unittest
from unittest.mock import patch

import compare_agents
import compare_messages


def metrics(side, service, service_name, event="chat.message-addressed.v1"):
    prefix = "chat" if side == "dotnet" else "messages"
    response = BytesIO((
        f"# TYPE {prefix}_service_info gauge\n"
        f'{prefix}_service_info{{service="{service}",service_name="{service_name}",otel_scope_name="Chat.Service"}} 1\n'
        f"# TYPE {prefix}_sse_events_sent_total counter\n"
        f'{prefix}_sse_events_sent_total{{event_type="{event}"}} 2\n'
    ).encode())
    response.status = 200
    response.headers = {"Content-Type": "text/plain; charset=utf-8; version=0.0.4"}
    with patch.object(compare_messages, "request", return_value=response):
        return compare_messages.messages_metrics("fixture", side)


class ServiceMetricsTest(unittest.TestCase):
    def test_only_intended_service_differences_are_normalized(self):
        reference = metrics("dotnet", "chat-messages", "chat-messages")
        self.assertEqual(reference, metrics("rust", "messages", "messages"))
        self.assertNotEqual(reference, metrics("rust", "messages", "messages", event="different"))

    def test_wrong_service_or_service_name_fails(self):
        for side, service, wrong in (("dotnet", "chat-messages", "messages"), ("rust", "messages", "chat-messages")):
            for pair in ((service, wrong), (wrong, service)):
                with self.subTest(side=side, labels=pair), self.assertRaises(AssertionError):
                    metrics(side, *pair)

    def test_agents_labels_must_belong_to_the_identity_gauge(self):
        labels = 'service="agents",service_name="agents"'
        sample = f'agents_service_info{{{labels}}} 1'
        self.assertEqual({"service": "agents"}, compare_agents.metric_service_label(sample, "rust"))
        with self.assertRaises(AssertionError):
            compare_agents.metric_service_label(f'# TYPE agents_service_info gauge\nother{{{labels}}} 1', "rust")


if __name__ == "__main__":
    unittest.main()
