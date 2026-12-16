"""A real LangGraph agent served by the real ag-ui-langgraph adapter: one node that interrupts for a choice and then
answers with it. No model, no network: what a crewmate (hostd's `agui` engine) meets is the adapter's own stream.

    python langgraph_agent.py <port> [legacy]

`legacy` builds the adapter the way its default is (emit_interrupt_outcome=False): the interrupt goes out as a CUSTOM
`on_interrupt` event and a plain RUN_FINISHED, which hostd must refuse by name instead of filing as done.
"""
import sys

import uvicorn
from ag_ui_langgraph import LangGraphAgent, add_langgraph_fastapi_endpoint
from fastapi import FastAPI
from langchain_core.messages import AIMessage
from langgraph.checkpoint.memory import MemorySaver
from langgraph.graph import END, START, MessagesState, StateGraph
from langgraph.types import interrupt


def ask(state: MessagesState):
    choice = interrupt(
        {
            "message": "Which format?",
            "reason": "choose",
            "responseSchema": {"type": "string", "enum": ["DANFE", "Pix"]},
        }
    )
    return {"messages": [AIMessage(content=f"Sent as {choice}.")]}


builder = StateGraph(MessagesState)
builder.add_node("ask", ask)
builder.add_edge(START, "ask")
builder.add_edge("ask", END)
graph = builder.compile(checkpointer=MemorySaver())

port = int(sys.argv[1])
legacy = len(sys.argv) > 2 and sys.argv[2] == "legacy"
agent = LangGraphAgent(name="invoices", graph=graph, emit_interrupt_outcome=not legacy)
app = FastAPI()
add_langgraph_fastapi_endpoint(app, agent, "/agent")

if __name__ == "__main__":
    uvicorn.run(app, host="127.0.0.1", port=port, log_level="warning")
