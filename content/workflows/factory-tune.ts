import { workflow, on } from "sdk";
import { brief, engineer, evals, promote } from "sdk/factory";

export default workflow({
  schema_version: 1,
  name: "factory-tune",
  triggers: [on("factory.step.recurring")],
  steps: [
    brief({ id: "plan" }),
    engineer({ id: "adjust", agent: "factory-engineer" }),
    evals({ onFail: "adjust", retries: 3 }),
    promote(),
  ],
});
