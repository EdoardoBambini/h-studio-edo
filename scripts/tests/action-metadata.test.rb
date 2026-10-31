# frozen_string_literal: true

require 'minitest/autorun'
require_relative '../check-action-metadata'

class ActionMetadataTest < Minitest::Test
  def fixture(step)
    { 'runs' => { 'using' => 'composite', 'steps' => [step] } }
  end

  def test_workflow_only_step_keys_are_rejected_before_a_hosted_runner_starts
    error = assert_raises(RuntimeError) do
      ActionMetadata.validate_composite(fixture('run' => 'echo ready', 'shell' => 'bash', 'timeout-minutes' => 12), 'fixture/action.yml')
    end
    assert_includes error.message, 'timeout-minutes'
  end

  def test_supported_composite_steps_and_explicit_shells
    ActionMetadata.validate_composite(fixture('run' => 'echo ready', 'shell' => 'bash', 'if' => "runner.os == 'Linux'"), 'fixture/action.yml')
    ActionMetadata.validate_composite(fixture('uses' => 'actions/checkout@v7', 'with' => { 'fetch-depth' => 0 }), 'fixture/action.yml')
    assert_raises(RuntimeError) { ActionMetadata.validate_composite(fixture('run' => 'echo ready'), 'fixture/action.yml') }
    assert_raises(RuntimeError) { ActionMetadata.validate_composite(fixture('uses' => 'actions/checkout@v7', 'shell' => 'bash'), 'fixture/action.yml') }
  end
end
