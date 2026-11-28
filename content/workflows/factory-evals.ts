import { workflow, on } from "sdk";
import { brief, engineer, evals, promote, handoff } from "sdk/factory";

export default workflow({
  schema_version: 1,
  name: "factory-evals",
  triggers: [on("factory.gate.escaped")],
  steps: [
    brief({ id: "plan" }),
    engineer({ id: "adjust", agent: "eval-engineer" }),
    evals({ requireOrigin: true, onFail: "adjust", retries: 3 }),
    promote(),
    handoff(),
  ],
});
