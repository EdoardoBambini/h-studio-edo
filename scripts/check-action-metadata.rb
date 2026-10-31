# frozen_string_literal: true

require 'yaml'

# actionlint validates workflow files, not local action.yml manifests. Composite
# steps have a smaller schema than workflow steps (notably no timeout-minutes).
# https://docs.github.com/en/actions/reference/workflows-and-actions/metadata-syntax#runs-for-composite-actions
module ActionMetadata
  STEP_KEYS = %w[name id if run shell working-directory env uses with continue-on-error].freeze

  def self.validate_composite(document, file)
    raise "#{file}: action metadata must be a mapping" unless document.is_a?(Hash)
    return unless document.dig('runs', 'using') == 'composite'

    steps = document.dig('runs', 'steps')
    raise "#{file}: composite runs.steps must be a nonempty array" unless steps.is_a?(Array) && !steps.empty?
    steps.each_with_index do |step, index|
      location = "#{file}: runs.steps[#{index}]"
      raise "#{location}: step must be a mapping" unless step.is_a?(Hash)
      unknown = step.keys - STEP_KEYS
      raise "#{location}: unsupported composite step keys: #{unknown.join(', ')}" unless unknown.empty?
      run = step.key?('run')
      uses = step.key?('uses')
      raise "#{location}: declare exactly one of run or uses" if run == uses
      raise "#{location}: run requires an explicit shell" if run && !step['shell'].is_a?(String)
      raise "#{location}: with is only valid for uses steps" if run && step.key?('with')
      raise "#{location}: shell and working-directory are only valid for run steps" if uses && (step.key?('shell') || step.key?('working-directory'))
    end
  end

  def self.check(files)
    files.each do |file|
      validate_composite(YAML.safe_load(File.read(file), aliases: false), file)
      puts "Action metadata valid: #{file}"
    end
  end
end

ActionMetadata.check(Dir['.github/actions/**/action.{yml,yaml}']) if $PROGRAM_NAME == __FILE__
