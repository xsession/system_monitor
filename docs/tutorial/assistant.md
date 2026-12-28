# 10. Ask the assistant

Let a language model look at the PC for you. This step is optional: it needs a model, and everything else works without one.

## Get a model

The quickest free way is [Ollama](https://ollama.com/). It needs about 6 GB of free memory for this model:

1. Install Ollama and start it.
2. Get a model that can use tools:

    ```sh
    ollama pull qwen3:8b
    ```

To use LM Studio or Claude instead, see [Assistant](../assistant.md#assistant).

## Connect it

1. In the dashboard, press **AI** at the top right.
2. Press **Find models on this PC**, and choose the model.
3. Press **Save and test**. The first time takes longer, because the model has to load.
4. When it says *It works*, press **Model** to get to the chat.

## Ask

![A question and its answer, with the steps the model took](../assets/tutorial/assistant.png){ width="380" }

*Example answers.*

1. Click **How is this PC doing?**
2. Watch the steps appear. Click one to see what the tool returned.
3. Compare a number in the answer with the same sensor on the **Sensors** page. Do this now and then: models can be wrong.

## Let it do something

1. Ask: *Warn me when the processor is too hot.*
2. The model looks up the sensor and suggests a rule. Check the value, then press **Allow** or **No**.
3. Open **Alerts**. The new rule is in the list, and you can change or delete it there.

!!! info "What happens inside"
    How a language model looks at your PC without being able to change it: [Assistant](../theory/assistant.md).

More: [Assistant and MCP](../assistant.md). Next: [keep it running](keep-running.md).
