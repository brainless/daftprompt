> ## Documentation Index
> Fetch the complete documentation index at: https://docs.neuralwatt.com/llms.txt
> Use this file to discover all available pages before exploring further.

# Create a chat completion

> OpenAI-compatible chat completion. The response adds a top-level
`energy` object and, on eligible non-trial, non-playground responses, cost headers.

For streaming requests the cost data cannot ride in the body, so it
arrives as an SSE comment on the final usage chunk — **before**
`data: [DONE]`, not after it:

```
data: {"id":"chatcmpl-...","choices":[...],"usage":{...}}

: cost {"request_cost_usd": 0.0034, "cache_savings_usd": 0.027, "allowance_remaining_usd": 47.66}

data: [DONE]
```

A client that waits for `[DONE]` and then reads a trailing comment will
never see it — the comment has already gone by. Parse comment lines as
they stream.




## OpenAPI

````yaml /openapi.yaml post /v1/chat/completions
openapi: 3.1.0
info:
  title: Neuralwatt API
  version: '2026-08-17'
  description: |
    Energy-transparent AI inference. The API is OpenAI-compatible: any client
    that speaks `/v1/chat/completions` works by changing the base URL and key.

    What is not in the OpenAI shape is the energy reporting — every response
    carries the physical energy the request consumed, and the usage endpoints
    report both consumed and charged energy. Those extensions are described
    here as schema rather than prose, because no client can guess them.
  contact:
    name: Neuralwatt Support
    url: https://neuralwatt.com
  x-logo:
    url: /logo/neuralwatt-light.svg
servers:
  - url: https://api.neuralwatt.com
    description: Production
security:
  - bearerAuth: []
tags:
  - name: Inference
    description: Chat completions and the model catalog.
  - name: Usage
    description: Usage, energy, and cost reporting for your own account.
  - name: Account
    description: Balance, limits, and subscription state.
paths:
  /v1/chat/completions:
    post:
      tags:
        - Inference
      summary: Create a chat completion
      description: >
        OpenAI-compatible chat completion. The response adds a top-level

        `energy` object and, on eligible non-trial, non-playground responses,
        cost headers.


        For streaming requests the cost data cannot ride in the body, so it

        arrives as an SSE comment on the final usage chunk — **before**

        `data: [DONE]`, not after it:


        ```

        data: {"id":"chatcmpl-...","choices":[...],"usage":{...}}


        : cost {"request_cost_usd": 0.0034, "cache_savings_usd": 0.027,
        "allowance_remaining_usd": 47.66}


        data: [DONE]

        ```


        A client that waits for `[DONE]` and then reads a trailing comment will

        never see it — the comment has already gone by. Parse comment lines as

        they stream.
      operationId: createChatCompletion
      requestBody:
        required: true
        content:
          application/json:
            schema:
              $ref: '#/components/schemas/ChatCompletionRequest'
      responses:
        '200':
          description: |
            A chat completion. When `stream` is true the body is instead an SSE
            stream of `text/event-stream` chunks terminated by `data: [DONE]`.
          headers:
            X-Request-Cost-USD:
              description: Cost of this request in USD, 6 decimal places.
              schema:
                type: string
                example: '0.003400'
            X-Cache-Savings-USD:
              description: Amount saved by prompt caching, in USD.
              schema:
                type: string
                example: '0.027000'
            X-Allowance-Remaining-USD:
              description: |
                Remaining account credit balance in USD. This is the overall
                balance, not the per-key allowance.
              schema:
                type: string
                example: '47.66'
            X-Session-Spent-USD:
              description: >-
                Cumulative session spend. Present only when a session ID is
                active.
              schema:
                type: string
                example: '1.230000'
            X-Session-Allowance-Remaining-USD:
              description: >-
                Remaining session allowance. Present only when a session
                allowance is set.
              schema:
                type: string
                example: '3.770000'
            X-NW-Service-Tier:
              description: The tier the request was actually served at.
              schema:
                type: string
                enum:
                  - standard
                  - flex
            X-NW-Flex-Tier:
              description: |
                The effective named Flex tier. With the preview catalog active,
                plain Flex returns `flex-35`, and a demoted preview request
                returns the tier that actually served it. Absent on standard
                requests and Flex requests with no named-tier grant, including
                when the preview runtime is off.
              schema:
                type: string
                enum:
                  - flex-10
                  - flex-35
                  - flex-50
            X-Flex-Applied:
              description: |
                Only present on Flex requests (absent otherwise). `true` when a
                Flex request was served on the Flex tier. When a
                Flex request ran on the standard tier instead, `false` with
                the reason, for example `false (non-streaming)`.
              schema:
                type: string
                example: 'true'
          content:
            application/json:
              schema:
                $ref: '#/components/schemas/ChatCompletionResponse'
        '400':
          $ref: '#/components/responses/BadRequest'
        '401':
          $ref: '#/components/responses/Unauthorized'
        '402':
          $ref: '#/components/responses/PaymentRequired'
        '429':
          $ref: '#/components/responses/RateLimited'
        '503':
          $ref: '#/components/responses/TierBlocked'
components:
  schemas:
    ChatCompletionRequest:
      type: object
      required:
        - model
        - messages
      properties:
        model:
          type: string
          description: Model ID or alias to use.
        messages:
          type: array
          items:
            $ref: '#/components/schemas/Message'
        temperature:
          type: number
          minimum: 0
          maximum: 2
          default: 1
          description: |
            Sampling temperature. Note the default is 1, not 0 — a model that
            looks non-deterministic is usually being called without this set.
        top_p:
          type: number
          minimum: 0
          maximum: 1
        max_tokens:
          type: integer
          description: Maximum tokens to generate.
        stream:
          type: boolean
          default: false
          description: |
            Stream the response as SSE.
        tools:
          type: array
          items:
            type: object
            additionalProperties: true
        tool_choice:
          description: Tool selection mode.
          oneOf:
            - type: string
            - type: object
              additionalProperties: true
        stop:
          oneOf:
            - type: string
            - type: array
              items:
                type: string
        reasoning_effort:
          type: string
          enum:
            - none
            - minimal
            - low
            - medium
            - high
            - xhigh
            - max
          description: |
            Reasoning depth, for models that publish levels. All seven values
            are accepted on every such model; a value outside the enum is
            rejected with a `400` naming the accepted literals — except on Kimi
            K3, which drops it and answers at its own default. How many
            DISTINCT behaviors the seven collapse onto, and which value you get
            when you send none, is per model (and per alias) — read
            `metadata.reasoning` from `GET /v1/models`, specifically
            `supported_efforts`, `default_effort` and `effort_aliases`.

            Reasoning is generated into the same budget as the answer: it counts
            against `max_tokens`, is billed at the output rate, and is reported
            under `usage.completion_tokens_details.reasoning_tokens`. If the
            budget runs out mid-thought the response is a `200` with
            `finish_reason: "length"` and a null `content`.
        thinking_token_budget:
          type: integer
          minimum: 1
          description: |
            Cap on the number of tokens the model may spend inside its reasoning
            phase before it is forced to emit content. A vLLM passthrough, so
            support tracks the serving build rather than the model family:
            it works on `deepseek-v4-pro`, while `deepseek-v4-flash` and
            `gemma-4-31b` reject it with a `400` (their vLLM line runs the V2
            model runner). Set it below `max_tokens` — the gap is the room
            guaranteed for the answer. A user-supplied value overrides any
            server-side default.
        service_tier:
          type: string
          enum:
            - auto
            - default
            - flex
            - flex-10
            - flex-35
            - flex-50
          description: |
            `flex` requests the default discounted, capacity-shed tier
            (`flex-35`). When the preview runtime is enabled on a model that
            offers Flex, `flex-10` and `flex-50` select named preview tiers;
            without preview enrollment they run and bill as `flex-35`. While
            the runtime is off, a named value on a standard model name still
            succeeds at the standard tier and full standard price; on a
            `-flex` model name it runs as plain Flex. Neither case returns
            `X-NW-Flex-Tier`, and tier-suffixed model names are invalid.
            On a standard model name, `auto` and `default` use the standard
            tier; they do not override a Flex model name's tier. Check the
            `X-NW-Flex-Tier` response header for the effective named tier.
            Prefer this over the `-flex` model suffix: it leaves the model
            name unchanged, which preserves cache affinity.
        user:
          type: string
          description: |
            An opaque end-user or conversation identifier. Used as the session
            fingerprint by the session endpoints when present.
      additionalProperties: true
    ChatCompletionResponse:
      type: object
      properties:
        id:
          type: string
          example: chatcmpl-abc123
        object:
          type: string
          example: chat.completion
        created:
          type: integer
          example: 1699000000
        model:
          type: string
          description: The model that served the request.
        service_tier:
          type: string
          enum:
            - standard
            - flex
          description: |
            The tier actually used. Check this rather than assuming — a flex
            request that could not be served on flex falls back silently.
        choices:
          type: array
          items:
            type: object
            properties:
              index:
                type: integer
              message:
                $ref: '#/components/schemas/Message'
              finish_reason:
                type: string
                example: stop
        usage:
          $ref: '#/components/schemas/Usage'
        energy:
          $ref: '#/components/schemas/Energy'
      additionalProperties: true
    Message:
      type: object
      required:
        - role
        - content
      properties:
        role:
          type: string
          enum:
            - system
            - user
            - assistant
            - tool
          description: |
            Note `developer` is not in this list. It is forwarded verbatim
            rather than mapped, so use `system`.
        content:
          oneOf:
            - type: string
            - type: array
              items:
                type: object
                additionalProperties: true
        name:
          type: string
        tool_calls:
          type: array
          items:
            type: object
            additionalProperties: true
        tool_call_id:
          type: string
        reasoning:
          type: string
          description: Prior-turn reasoning content, preserved across turns.
        reasoning_content:
          type: string
          description: Alias for `reasoning` (o-series / GLM / Qwen convention).
      additionalProperties: true
    Usage:
      type: object
      properties:
        prompt_tokens:
          type: integer
          example: 20
        completion_tokens:
          type: integer
          example: 10
        total_tokens:
          type: integer
          example: 30
        prompt_tokens_details:
          type: object
          properties:
            cached_tokens:
              type: integer
              example: 12
              description: |
                Prompt tokens served from the prefix cache. Included in
                `prompt_tokens`, but they skip prefill recomputation and so
                cost less energy.
    Energy:
      type: object
      description: |
        Physical energy consumed by this request, exactly as measured (a
        benchmark estimate where measurement failed) — never
        discounted, never adjusted for pricing. This is **not** your bill: the
        charged amount is the pricing base × pricing multiplier, and the
        pricing base differs from this consumed figure wherever a billing-side
        attribution rule applied (the per-server cap or token-weight floor).
        See the energy methodology doc's Consumed vs. Charged section.

        When no measurement was available the object collapses to
        `{"measurement_available": false}` alone — every other field below is
        absent rather than zeroed, because zero would read as "measured as
        zero". The carbon fields follow the same omit-when-unavailable rule
        independently, so energy can be present while carbon is missing.
      properties:
        energy_joules:
          type: number
          example: 5.23
        energy_kwh:
          type: number
          example: 0.00000145
          description: Measured (consumed) energy for this request; not the billed amount.
        avg_power_watts:
          type: number
          description: Mean power draw attributed to this request over its duration.
        duration_seconds:
          type: number
          example: 0.0183
        measurement_available:
          type: boolean
          description: |
            Present and `false` when no measurement was available; in that case
            it is the only field returned.
        attribution_method:
          type: string
          example: time_weighted
          description: How the server's energy draw was attributed to this request.
        attribution_ratio:
          type: number
          description: |
            The share of the server's draw attributed to this request. See the
            energy methodology page for how it is derived.
        carbon_g_co2eq:
          type: number
          description: |
            Emissions for this request. Omitted, not zeroed, when unavailable —
            and it gates the three fields below.
        grid_carbon_intensity_gco2perkwhr:
          type: number
          description: Grid carbon intensity at the serving location.
        grid_id:
          type: string
          description: Identifier for the grid region the request was served in.
        carbon_source:
          type: string
          description: |
            Provenance of the carbon figure. May appear on its own when the
            source is known but no figure could be computed.
      additionalProperties: true
    Error:
      type: object
      properties:
        error:
          type: object
          properties:
            type:
              type: string
            code:
              type: string
            message:
              type: string
      required:
        - error
    RateLimitError:
      type: object
      properties:
        error:
          type: object
          properties:
            type:
              type: string
              example: rate_limit_error
            code:
              type: string
              example: concurrent_budget_exceeded
              description: |
                Which limit was hit — for example `concurrent_budget_exceeded`
                or `tpm_uncached_exceeded`. `tpm_uncached_request_too_large`
                means this one request has more cold-prefill tokens than
                the per-minute limit, so it can never succeed as sent.
            message:
              type: string
            retryable:
              type: boolean
              description: |
                `false` means retrying the same request will not succeed.
                Don't retry it.
            retry_strategy:
              type: object
              description: |
                How to retry this specific limit. Read it rather than applying
                a fixed backoff — the limits drain on different timescales.
              properties:
                type:
                  type: string
                  example: concurrent_drain
                suggested_initial_delay_s:
                  type: number
                max_delay_s:
                  type: number
                backoff:
                  type: string
                  example: exponential
                backoff_base:
                  type: number
                jitter:
                  type: boolean
            context:
              type: object
              properties:
                model:
                  type: string
                limit_type:
                  type: string
                  example: concurrent
                request_uncached_tokens:
                  type: integer
                  description: |
                    Only on `tpm_uncached_request_too_large`: this
                    request's cold-prefill token count.
      required:
        - error
  responses:
    BadRequest:
      description: Malformed request, or a context length the model cannot accept.
      content:
        application/json:
          schema:
            $ref: '#/components/schemas/Error'
    Unauthorized:
      description: Missing or invalid API key.
      content:
        application/json:
          schema:
            $ref: '#/components/schemas/Error'
    PaymentRequired:
      description: |
        Out of credit, or an overage cap reached. Add credit or raise the cap.
      content:
        application/json:
          schema:
            $ref: '#/components/schemas/Error'
    RateLimited:
      description: |
        A rate limit was hit. The body names which one and how to retry — read
        `error.retry_strategy` for guidance. Honor `Retry-After` when present;
        otherwise retry transient failures with exponential backoff and jitter.
      content:
        application/json:
          schema:
            $ref: '#/components/schemas/RateLimitError'
    TierBlocked:
      description: |
        Flex-tier capacity shedding — the request was intentionally not
        admitted. Retry on the standard tier or later.
      content:
        application/json:
          schema:
            $ref: '#/components/schemas/Error'
  securitySchemes:
    bearerAuth:
      type: http
      scheme: bearer
      description: 'Your API key, sent as `Authorization: Bearer sk-...`.'

````

This documentation is built and hosted on [Mintlify](https://mintlify.com), a developer documentation platform.
