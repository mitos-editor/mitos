(block_mapping_pair
  key: (flow_node) @name
  value: [
    (block_node
      [
        (block_mapping)
        (block_sequence)
      ])
    (flow_node
      [
        (flow_mapping)
        (flow_sequence)
      ])
  ]) @scope.field

(flow_pair
  key: (flow_node) @name
  value: (flow_node
    [
      (flow_mapping)
      (flow_sequence)
    ])) @scope.field
